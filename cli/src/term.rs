//! Terminal capabilities and colour, decided once per process.
//!
//! Rules (shared by every command):
//! - colour only when the stream it is written to is a TTY (or
//!   `CLICOLOR_FORCE` is set), `NO_COLOR` is unset or empty, `TERM` is not
//!   `dumb`, and `--no-color` was not given;
//! - Unicode symbols only when the locale is UTF-8 and `TERM` is not `dumb`,
//!   otherwise plain ASCII stand-ins;
//! - width from `COLUMNS`, then the terminal, then 80.
//!
//! Nothing here runs at startup beyond reading a few environment variables
//! on first use.

use std::io::IsTerminal;
use std::sync::atomic::{AtomicBool, Ordering};

static NO_COLOR_FLAG: AtomicBool = AtomicBool::new(false);

/// `--no-color` on the command line.
pub fn disable_color() {
    NO_COLOR_FLAG.store(true, Ordering::Relaxed);
}

/// Reads one environment variable. The real one is `std::env::var`; tests
/// pass a fixed table so they never touch the process environment.
pub type Env<'a> = &'a dyn Fn(&str) -> Option<String>;

fn real_env(key: &str) -> Option<String> {
    std::env::var(key).ok()
}

fn term_is_dumb_in(env: Env) -> bool {
    env("TERM").is_some_and(|t| t == "dumb")
}

/// Colour is allowed at all (independent of which stream is a TTY).
pub fn color_allowed() -> bool {
    color_allowed_in(&real_env, NO_COLOR_FLAG.load(Ordering::Relaxed))
}

/// [`color_allowed`] for a given environment and `--no-color` flag.
pub fn color_allowed_in(env: Env, no_color_flag: bool) -> bool {
    !no_color_flag && env("NO_COLOR").is_none_or(|v| v.is_empty()) && !term_is_dumb_in(env)
}

/// `CLICOLOR_FORCE=1`: colour even when piped (for pagers like `less -R`
/// and for tests). `NO_COLOR`, `--no-color` and `TERM=dumb` still win.
pub fn color_forced() -> bool {
    std::env::var("CLICOLOR_FORCE").is_ok_and(|v| !v.is_empty() && v != "0")
}

/// The locale says UTF-8 and the terminal is not `dumb`.
pub fn unicode() -> bool {
    unicode_in(&real_env)
}

/// [`unicode`] for a given environment.
pub fn unicode_in(env: Env) -> bool {
    if term_is_dumb_in(env) {
        return false;
    }
    if cfg!(windows) {
        return true;
    }
    ["LC_ALL", "LC_CTYPE", "LANG"]
        .iter()
        .filter_map(|k| env(k))
        .find(|v| !v.is_empty())
        .map(|v| {
            let v = v.to_ascii_lowercase();
            v.contains("utf-8") || v.contains("utf8")
        })
        .unwrap_or(false)
}

/// How many colors the terminal can show.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Depth {
    /// Any color.
    Full,
    /// The 256 numbered colors.
    Indexed,
    /// The 16 basic colors.
    Basic,
}

/// Full color when `COLORTERM` says so, else 256 colors when `TERM` does.
pub fn depth() -> Depth {
    depth_in(&real_env)
}

/// [`depth`] for a given environment.
pub fn depth_in(env: Env) -> Depth {
    if env("COLORTERM").is_some_and(|v| v == "truecolor" || v == "24bit") {
        Depth::Full
    } else if env("TERM").is_some_and(|v| v.contains("256color")) {
        Depth::Indexed
    } else {
        Depth::Basic
    }
}

/// Usable output width in columns (never below 40).
pub fn width() -> usize {
    let cols = std::env::var("COLUMNS")
        .ok()
        .and_then(|c| c.trim().parse::<usize>().ok())
        .filter(|c| *c > 0)
        .or_else(|| {
            if std::io::stdout().is_terminal() || std::io::stderr().is_terminal() {
                ratatui::crossterm::terminal::size()
                    .ok()
                    .map(|(w, _)| w as usize)
                    .filter(|w| *w > 0)
            } else {
                None
            }
        })
        .unwrap_or(80);
    cols.max(40)
}

#[derive(Clone, Copy)]
pub enum Stream {
    Stdout,
    Stderr,
}

impl Stream {
    pub fn is_tty(self) -> bool {
        match self {
            Stream::Stdout => std::io::stdout().is_terminal(),
            Stream::Stderr => std::io::stderr().is_terminal(),
        }
    }
}

/// Styles text for one output stream. Colours are informational, never
/// decorative: green success · red error · yellow warning · cyan status ·
/// gray detail.
#[derive(Clone, Copy)]
pub struct Paint {
    pub enabled: bool,
    pub unicode: bool,
}

#[allow(clippy::new_without_default)]
impl Paint {
    /// Paint for stdout.
    pub fn new() -> Self {
        Self::for_stream(Stream::Stdout)
    }

    pub fn stderr() -> Self {
        Self::for_stream(Stream::Stderr)
    }

    pub fn for_stream(stream: Stream) -> Self {
        Self {
            enabled: (stream.is_tty() || color_forced()) && color_allowed(),
            unicode: unicode(),
        }
    }

    /// Fixed settings, for tests and snapshots.
    pub fn fixed(enabled: bool, unicode: bool) -> Self {
        Self { enabled, unicode }
    }

    fn wrap(&self, code: &str, text: &str) -> String {
        if self.enabled && !text.is_empty() {
            format!("\x1b[{code}m{text}\x1b[0m")
        } else {
            text.to_string()
        }
    }
    pub fn status(&self, t: &str) -> String {
        self.wrap("36", t)
    }
    pub fn success(&self, t: &str) -> String {
        self.wrap("32", t)
    }
    pub fn error(&self, t: &str) -> String {
        self.wrap("31", t)
    }
    pub fn error_bold(&self, t: &str) -> String {
        self.wrap("1;31", t)
    }
    pub fn warn(&self, t: &str) -> String {
        self.wrap("33", t)
    }
    pub fn warn_bold(&self, t: &str) -> String {
        self.wrap("1;33", t)
    }
    pub fn info_bold(&self, t: &str) -> String {
        self.wrap("1;36", t)
    }
    pub fn gutter(&self, t: &str) -> String {
        self.wrap("34", t)
    }
    pub fn gray(&self, t: &str) -> String {
        self.wrap("90", t)
    }
    pub fn bold(&self, t: &str) -> String {
        self.wrap("1", t)
    }
    pub fn changed(&self, t: &str) -> String {
        self.wrap("1;32", t)
    }

    /// A symbol with an ASCII stand-in for non-UTF-8 terminals.
    pub fn sym(&self, uni: &'static str, ascii: &'static str) -> &'static str {
        if self.unicode {
            uni
        } else {
            ascii
        }
    }
    pub fn ok_mark(&self) -> String {
        self.success(self.sym("✓", "[ok]"))
    }
    pub fn err_mark(&self) -> String {
        self.error(self.sym("✗", "error:"))
    }
    pub fn warn_mark(&self) -> String {
        self.warn(self.sym("!", "[!]"))
    }
    pub fn dot(&self) -> &'static str {
        self.sym("·", "-")
    }
    /// The accent arrow used in headings and prompts: `›` or `>`.
    pub fn chevron(&self) -> &'static str {
        self.sym("›", ">")
    }
    /// A command heading such as `riscvsim › serve`, with the two-space margin.
    pub fn heading(&self, command: &str) -> String {
        format!("  {} {} {}", self.bold("riscvsim"), self.status(self.chevron()), self.bold(command))
    }
    /// A key hint such as `Enter next`: the key in cyan, the action dim.
    pub fn key(&self, key: &str, action: &str) -> String {
        format!("{} {}", self.status(key), self.gray(action))
    }
}

/// Terminal columns `s` takes up. Every width in the program and its tests
/// goes through this one function. It is the measure ratatui lays cells out
/// with (unicode-width 0.2, via `Span::width`), so text we measure and text
/// ratatui draws always agree. (ratatui also links unicode-width 0.1 through
/// unicode-truncate; nothing here calls that one.)
pub fn text_width(s: &str) -> usize {
    ratatui::text::Span::raw(s).width()
}

/// Columns one character takes up, measured like [`text_width`].
pub fn char_width(c: char) -> usize {
    let mut buf = [0u8; 4];
    text_width(c.encode_utf8(&mut buf))
}

/// Visible width of a string that may contain our SGR escapes.
pub fn visible_width(s: &str) -> usize {
    let mut n = 0;
    let mut run = String::new();
    let mut in_esc = false;
    for c in s.chars() {
        if in_esc {
            if c == 'm' {
                in_esc = false;
            }
        } else if c == '\x1b' {
            n += text_width(&run);
            run.clear();
            in_esc = true;
        } else {
            run.push(c);
        }
    }
    n + text_width(&run)
}

/// Thousands separators: 1234567 -> "1,234,567".
pub fn group_thousands(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::with_capacity(s.len() + s.len() / 3);
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// Word-wrap `text` to `width` columns.
pub fn wrap(text: &str, width: usize) -> Vec<String> {
    let mut lines = Vec::new();
    let mut cur = String::new();
    for word in text.split_whitespace() {
        let need = if cur.is_empty() { text_width(word) } else { text_width(&cur) + 1 + text_width(word) };
        if need > width && !cur.is_empty() {
            lines.push(std::mem::take(&mut cur));
        }
        if !cur.is_empty() {
            cur.push(' ');
        }
        cur.push_str(word);
    }
    if !cur.is_empty() {
        lines.push(cur);
    }
    lines
}

/// Word-wrap `text` to at most `max_lines` lines of `width` columns. When it
/// does not fit, the last line ends at a word boundary with an ellipsis.
pub fn wrap_at_most(text: &str, width: usize, max_lines: usize, unicode: bool) -> Vec<String> {
    let mut lines = wrap(text, width);
    if lines.len() <= max_lines || max_lines == 0 {
        return lines;
    }
    let ellipsis = if unicode { "…" } else { "..." };
    let rest = lines[max_lines - 1..].join(" ");
    lines.truncate(max_lines - 1);
    let mut last = String::new();
    for word in rest.split_whitespace() {
        let next = if last.is_empty() { word.to_string() } else { format!("{last} {word}") };
        if text_width(&next) + text_width(ellipsis) > width {
            break;
        }
        last = next;
    }
    last.push_str(ellipsis);
    lines.push(last);
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wrap_at_most_ends_on_a_word() {
        let t = "addi needs x1 from addi, so it is forwarded from the EX/MEM latch and nobody waits.";
        assert_eq!(wrap_at_most(t, 40, 2, true).len(), 2);
        assert_eq!(wrap_at_most(t, 30, 2, true), vec!["addi needs x1 from addi, so it", "is forwarded from the EX/MEM…"]);
        assert_eq!(wrap_at_most(t, 30, 2, false)[1], "is forwarded from the...");
        assert_eq!(wrap_at_most(t, 200, 2, true), vec![t.to_string()]);
    }

    #[test]
    fn color_depth_follows_the_environment() {
        let depth = |colorterm: Option<&str>, term: &str| {
            depth_in(&|key: &str| match key {
                "COLORTERM" => colorterm.map(String::from),
                "TERM" => Some(term.to_string()),
                _ => None,
            })
        };
        assert_eq!(depth(Some("truecolor"), "xterm"), Depth::Full);
        assert_eq!(depth(Some("24bit"), "xterm-256color"), Depth::Full);
        assert_eq!(depth(Some("yes"), "xterm-256color"), Depth::Indexed);
        assert_eq!(depth(None, "screen-256color"), Depth::Indexed);
        assert_eq!(depth(None, "xterm"), Depth::Basic);
    }

    #[test]
    fn disabled_paint_emits_no_escapes() {
        let p = Paint::fixed(false, true);
        let s = format!("{}{}{}", p.error("x"), p.bold("y"), p.ok_mark());
        assert!(!s.contains('\x1b'));
    }

    #[test]
    fn ascii_fallback_marks() {
        let p = Paint::fixed(false, false);
        assert_eq!(p.ok_mark(), "[ok]");
        assert_eq!(p.err_mark(), "error:");
    }

    #[test]
    fn visible_width_ignores_sgr() {
        let p = Paint::fixed(true, true);
        assert_eq!(visible_width(&p.error("abc")), 3);
    }

    #[test]
    fn thousands() {
        assert_eq!(group_thousands(0), "0");
        assert_eq!(group_thousands(999), "999");
        assert_eq!(group_thousands(1000), "1,000");
        assert_eq!(group_thousands(1234567), "1,234,567");
    }

    #[test]
    fn wraps_words() {
        assert_eq!(wrap("aa bb cc", 5), vec!["aa bb", "cc"]);
    }
}

/// Full-screen drawing for small interactive views (the demo tour). All
/// cursor control lives here, so callers only hand over finished lines.
pub mod screen {
    use ratatui::crossterm::cursor::{Hide, Show};
    use ratatui::crossterm::execute;
    use ratatui::crossterm::terminal::{
        disable_raw_mode, enable_raw_mode, BeginSynchronizedUpdate, EndSynchronizedUpdate, EnterAlternateScreen,
        LeaveAlternateScreen,
    };
    use std::io::Write;

    /// Switch to the alternate screen with raw keys and a hidden cursor.
    pub fn enter() -> std::io::Result<()> {
        enable_raw_mode()?;
        execute!(std::io::stdout(), EnterAlternateScreen, Hide)
    }

    /// Put the terminal back exactly as it was.
    pub fn leave() -> std::io::Result<()> {
        let raw = disable_raw_mode();
        execute!(std::io::stdout(), EndSynchronizedUpdate, LeaveAlternateScreen, Show)?;
        raw
    }

    /// The bytes that redraw the whole screen in place: home, each line
    /// cleared to its end, then everything below cleared. Built as one
    /// string and written in one go (inside a synchronized update where the
    /// terminal supports it), so there is never a flicker.
    pub fn frame(lines: &[String], rows: usize) -> String {
        let mut out = String::from("\x1b[H");
        for (i, line) in lines.iter().take(rows).enumerate() {
            out.push_str(line);
            out.push_str("\x1b[K");
            if i + 1 < rows.min(lines.len()) {
                out.push_str("\r\n");
            }
        }
        out.push_str("\x1b[J");
        out
    }

    pub fn draw(lines: &[String], rows: usize) -> std::io::Result<()> {
        let mut stdout = std::io::stdout().lock();
        execute!(stdout, BeginSynchronizedUpdate)?;
        stdout.write_all(frame(lines, rows).as_bytes())?;
        execute!(stdout, EndSynchronizedUpdate)?;
        stdout.flush()
    }

    /// Terminal size as (columns, rows), with a safe default.
    pub fn size() -> (usize, usize) {
        // Some pseudo-terminals report 0x0; treat that as unknown.
        match ratatui::crossterm::terminal::size() {
            Ok((w, h)) if w > 0 && h > 0 => (w as usize, h as usize),
            _ => (80, 24),
        }
    }
}
