//! `riscvsim tui` — the full-screen interactive simulator.
//!
//! Panels for the program, its registers and memory and the five pipeline
//! stages, one plain sentence about each cycle, and a single input line.
//! Driven by the same sim-engine pipeline as the browser simulator.

mod app;
mod background;
pub mod code;
mod commands;
mod copy;
mod draw;
mod editor;
mod logo;
#[cfg(test)]
mod picture;
mod prefs;
mod signals;
pub mod samples;
mod theme;

pub use app::ServeRequest;

use app::App;
use background::Reply;
use ratatui::backend::CrosstermBackend;
use ratatui::crossterm::event::{
    DisableBracketedPaste, DisableMouseCapture, EnableBracketedPaste, EnableMouseCapture, Event, KeyEventKind,
};
use ratatui::crossterm::cursor::Show;
use ratatui::crossterm::terminal::{
    disable_raw_mode, enable_raw_mode, BeginSynchronizedUpdate, EndSynchronizedUpdate,
    EnterAlternateScreen, LeaveAlternateScreen,
};
use ratatui::crossterm::{event, execute};
use ratatui::Terminal;
use std::io::{self, IsTerminal, Write};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub struct Opts {
    pub file: Option<PathBuf>,
    /// --tour: open on the start screen, even with a file.
    pub force_tour: bool,
    /// Register width, from `--xlen` (32 or 64).
    pub xlen: u32,
}

/// Put the terminal back the way we found it. Safe to call more than once
/// (normal exit, error, suspending, and the panic hook all call it).
fn restore_terminal() -> io::Result<()> {
    let raw = disable_raw_mode();
    leave_screen(&mut io::stdout())?;
    raw
}

/// The mouse goes back to the terminal whatever `/mouse` says: turning it
/// off twice does no harm, and leaving it on does.
fn leave_screen(out: &mut impl Write) -> io::Result<()> {
    execute!(out, EndSynchronizedUpdate, DisableBracketedPaste, DisableMouseCapture, LeaveAlternateScreen, Show)
}

fn enter_screen(mouse: bool) -> io::Result<()> {
    enable_raw_mode()?;
    execute!(io::stdout(), EnterAlternateScreen, EnableBracketedPaste)?;
    set_mouse(mouse)
}

fn set_mouse(on: bool) -> io::Result<()> {
    if on { execute!(io::stdout(), EnableMouseCapture) } else { execute!(io::stdout(), DisableMouseCapture) }
}

/// Restores the terminal on every way out of `run`, also an early return.
struct Screen;

impl Drop for Screen {
    fn drop(&mut self) {
        let _ = restore_terminal();
    }
}

/// Returns a [`ServeRequest`] when the session ended via `/serve` — the caller
/// starts the server after the terminal is restored.
pub fn run(opts: Opts) -> Result<Option<ServeRequest>, String> {
    if !io::stdout().is_terminal() {
        return Err(
            "the interactive simulator needs a terminal; output is redirected. \
             Use riscvsim run <file.s> for plain output"
                .into(),
        );
    }
    if std::env::var("TERM").map(|t| t == "dumb").unwrap_or(false) {
        return Err(
            "TERM=dumb: the interactive simulator needs a full terminal. \
             Use riscvsim run <file.s> for plain output"
                .into(),
        );
    }

    // Load the program: an explicit file, or the first built-in sample.
    let (file_path, file_name, source) = match &opts.file {
        Some(path) => {
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_else(|| path.display().to_string());
            let source = std::fs::read_to_string(path)
                .map_err(|e| format!("could not read {}: {e}", path.display()))?;
            (Some(path.clone()), name, source)
        }
        None => {
            // A 64-bit session starts with the 64-bit sample.
            let s = if opts.xlen == 64 { &samples::RV64_SAMPLE } else { &samples::SAMPLES[0] };
            (None, s.file.to_string(), s.source.to_string())
        }
    };

    let update_status = Arc::new(Mutex::new(None));
    crate::update::spawn_status_check(env!("CARGO_PKG_VERSION"), update_status.clone());
    let install_method = crate::doctor::active_install_method();
    let mut app = App::new(
        file_path,
        source,
        file_name,
        opts.force_tour,
        update_status,
        install_method,
    );
    app.xlen = if app.lang == code::Lang::Asm && crate::server::has_xlen_marker(&app.source) { 64 } else { opts.xlen };
    crate::doctor::spawn_newer_copy_check(env!("CARGO_PKG_VERSION"), app.newer_copy.clone());
    app.boot();

    let screen = Screen;
    signals::watch();
    enter_screen(app.prefs.mouse).map_err(|e| e.to_string())?;
    // If anything panics mid-frame, put the terminal back together before
    // the panic message prints — a raw-mode shell is worse than a crash.
    let orig_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let _ = restore_terminal();
        orig_hook(info);
    }));

    let backend = CrosstermBackend::new(io::stdout());
    let mut terminal = Terminal::new(backend).map_err(|e| e.to_string())?;
    let result = event_loop(&mut terminal, &mut app);

    let _ = std::panic::take_hook(); // drop our hook
    drop(screen);
    restore_terminal().map_err(|e| e.to_string())?;
    result.map_err(|e| e.to_string())?;

    Ok(app.serve_request.take())
}

/// How long the first frame may wait for the terminal's background color.
const REPLY_WAIT: Duration = Duration::from_millis(100);

/// Ask for the background color, and wait a moment for the answer. Keys
/// pressed meanwhile count as usual. A late answer still changes the theme.
fn ask_background(app: &mut App, reply: &mut Reply) -> io::Result<()> {
    app.ask_background = false;
    reply.expect();
    let mut out = io::stdout();
    out.write_all(background::QUESTION.as_bytes())?;
    out.flush()?;
    let until = Instant::now() + REPLY_WAIT;
    while reply.light.is_none() {
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() || !event::poll(left)? {
            break;
        }
        take_event(app, reply, event::read()?);
    }
    app.saw_background(reply.light.take());
    Ok(())
}

fn take_event(app: &mut App, reply: &mut Reply, event: Event) {
    match event {
        Event::Key(key) if key.kind != KeyEventKind::Release => {
            for key in reply.feed(key) {
                app.on_key(key);
            }
        }
        Event::Mouse(me) => app.on_mouse(me),
        Event::Paste(text) => app.on_paste(&text),
        _ => {}
    }
}

fn event_loop(
    terminal: &mut Terminal<CrosstermBackend<io::Stdout>>,
    app: &mut App,
) -> io::Result<()> {
    let mut reply = Reply::default();
    let mut mouse = app.prefs.mouse;
    loop {
        if let Some(request) = signals::asked() {
            // Whatever ends the program, the work in it is kept.
            app.keep_copy();
            restore_terminal()?;
            signals::obey(request);
            enter_screen(app.prefs.mouse)?;
            terminal.clear()?;
        }
        if mouse != app.prefs.mouse {
            mouse = app.prefs.mouse;
            set_mouse(mouse)?;
        }
        if app.ask_background {
            ask_background(app, &mut reply)?;
        }
        // Synchronized output: the terminal shows the whole frame at once
        // (no tearing); ratatui itself only writes the cells that changed.
        execute!(terminal.backend_mut(), BeginSynchronizedUpdate)?;
        let drawn = terminal.draw(|f| draw::draw(f, app)).map(|_| ());
        execute!(terminal.backend_mut(), EndSynchronizedUpdate)?;
        drawn?;

        // Block until input or the next animation frame is due; drain every
        // queued event before redrawing so clicks and keys never wait on
        // the render loop.
        if event::poll(app.tick_timeout())? {
            loop {
                match event::read()? {
                    // Redraw at the new size right away (ratatui resizes its
                    // buffers and repaints everything on the next draw).
                    Event::Resize(_, _) => terminal.autoresize()?,
                    event => take_event(app, &mut reply, event),
                }
                // An Escape may be the start of a late answer: give the
                // rest of it a moment before calling it a key press.
                let wait = Duration::from_millis(if reply.unsure() { 20 } else { 0 });
                if !event::poll(wait)? {
                    break;
                }
            }
            if reply.unsure() {
                for key in reply.release() {
                    app.on_key(key);
                }
            }
            if let Some(light) = reply.light.take() {
                app.saw_background(Some(light));
            }
        }
        app.tick();
        if app.quit {
            return Ok(());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn leaving_the_screen_gives_the_mouse_back() {
        let mut out = Vec::new();
        leave_screen(&mut out).unwrap();
        let out = String::from_utf8(out).unwrap();
        // Clicks, drags, every movement, and the two ways to report them.
        for mode in ["1000", "1002", "1003", "1006", "1015", "2004", "1049"] {
            assert!(out.contains(&format!("\x1b[?{mode}l")), "{mode} stays on: {out:?}");
        }
        assert!(out.contains("\x1b[?25h"), "the cursor is back");
    }
}
