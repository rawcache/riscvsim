//! TUI application state and update logic (no rendering here).

use super::code::{self, Built, Lang, Stack, Translation, Verdict};
use super::commands::{self, Command, COMMANDS, MORE, OLD_NAMES};
use super::editor::{self, Editor};
use super::logo;
use super::prefs::{self, Prefs, Unsaved};
use super::samples::EXAMPLES;
use super::theme::{self, Theme};
use crate::explain::{self, Names, Work};
use crate::machine::{Machine, Snap as Snapshot, StageState};
use crate::term::Depth;
use ratatui::crossterm::event::{
    KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use ratatui::layout::{Position, Rect};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver};
use std::time::{Duration, Instant};

const DATA_BASE: u64 = sim_engine::DATA_BASE as u64;
const STACK_VIEW: u64 = 0x7fff_ff80;

/// `/finish` pauses here, so a program that never ends cannot hang the screen.
pub const FINISH_LIMIT: u64 = 200_000;

/// How fast Space plays.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Speed {
    Slow,
    Normal,
    Fast,
}

impl Speed {
    pub fn cycles_per_second(self) -> u32 {
        match self {
            Speed::Slow => 1,
            Speed::Normal => 2,
            Speed::Fast => 10,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Speed::Slow => "slow",
            Speed::Normal => "normal",
            Speed::Fast => "fast",
        }
    }
}

/// What the right side shows.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum View {
    /// The program in a language: what runs, or a translation.
    Code(Lang),
    Registers,
    Memory,
    /// What the program printed.
    Output,
    Log,
}

/// The questions that open over the program. They all look and work alike.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Popup {
    Start,
    Examples,
    Files,
    To,
    Refused,
    Speed,
    Theme,
    Motion,
    Mouse,
    Break,
    New,
    Language,
    /// Save before leaving?
    Save,
    /// Write over a file that is already there?
    Replace,
    /// Open the work that was not saved last time?
    Unsaved,
}

/// What waits while the save popup is open.
#[derive(Clone, Debug)]
enum Leaving {
    Quit,
    Example(usize, Option<Lang>),
    Demo(usize),
    Tour,
    File { path: PathBuf, shown: String, run: bool },
    New(Lang),
    Paste(String),
    /// The unsaved work from last time.
    Copy,
    Serve(ServeRequest),
}

/// Where the keyboard is.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Side {
    /// Running the program, a line or a cycle at a time.
    Stepping,
    /// Writing in the program, on the left.
    Code,
    /// Moving through what the right side shows.
    Result,
}

/// The first-time pages, while they are open.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Intro {
    /// 1 asks for the colors, 2 shows the keys.
    pub page: u8,
    /// The marked choice on page 1.
    pub sel: usize,
    /// The colors to go back to when the choice is not taken.
    theme: Theme,
}

/// The choices of page 1.
pub const INTRO_THEMES: [(Theme, &str); 3] = [(Theme::Auto, "Match my terminal"), (Theme::Dark, "Dark"), (Theme::Light, "Light")];

/// How things were when the writing began. Without a change they stay so.
struct Visit {
    source: String,
    xlen: u32,
    view: View,
    code_scroll: Option<usize>,
    /// Something was typed, also when it was taken back.
    typed: bool,
    /// A translation took the place of `view`, which is about a program
    /// that is not the one on the left any more.
    covered: bool,
}

/// How long after the last key a program being written is translated.
const TRANSLATE_AFTER: Duration = Duration::from_millis(300);
/// How long after a change the unsaved copy is written.
const COPY_AFTER: Duration = Duration::from_secs(3);

/// What a popup asks: its title, a sentence, and (choice, description) rows.
pub struct Question {
    pub title: String,
    pub text: String,
    pub choices: Vec<(String, String)>,
}

/// What one run of the program from start to end showed.
#[derive(Default)]
pub struct Trial {
    /// Cycles until it ends. `None` when it does not end in time.
    pub total: Option<u64>,
    /// The first wait, for the result.
    pub waited: Option<String>,
}

/// Look for the first wait only this far in: it is nearly always early.
const WAIT_SEARCH: u64 = 5_000;
/// A trial this short is over before the first frame. A longer one goes on
/// in the background, so a program that never ends opens at once too.
const TRIAL_AT_ONCE: u64 = 5_000;

/// A copy of the program on its way to the end.
struct TrialRun {
    machine: Machine,
    names: Names,
    cycle: u64,
    trial: Trial,
}

impl TrialRun {
    /// Go on until cycle `last`. True when the program ended before that.
    fn until(&mut self, last: u64) -> bool {
        while self.cycle < last && self.trial.total.is_none() {
            let before = self.machine.fetch_pc();
            self.machine.step_cycle();
            self.cycle += 1;
            // Fetch stands still while an instruction waits.
            if self.trial.waited.is_none() && self.cycle <= WAIT_SEARCH && self.machine.fetch_pc() == before {
                self.trial.waited = waited(&self.machine.snapshot(), &self.names);
            }
            if self.machine.halted() {
                self.trial.total = Some(self.cycle);
            }
        }
        self.trial.total.is_some()
    }
}

/// "add waited for t1 while lw read it from memory."
fn waited(snap: &Snapshot, names: &Names) -> Option<String> {
    if !explain::waiting(snap) {
        return None;
    }
    let text = |name| snap.stages.iter().find(|s| s.name == name)?.text.as_deref();
    let (held, load) = (text("ID")?, text("MEM")?);
    let word = load.split(|c: char| c == ',' || c.is_whitespace()).filter(|w| !w.is_empty()).nth(1)?;
    let reg = names.name(explain::reg_index(word)?);
    Some(format!("{} waited for {reg} while {} read it from memory.", explain::mnemonic(held), explain::mnemonic(load)))
}

/// Every clickable thing on screen. Rebuilt as hit regions each frame.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Act {
    /// Enter: the next source line in C and C++, else the next cycle. At
    /// the end it starts over.
    Step,
    Cycle,
    Back,
    RunPause,
    Show(View),
    NextView,
    Browse,
    Submit,
    Cancel,
    Command(usize),
    Choice(usize),
    /// The language examples open in.
    Opens(Lang),
    Help,
    /// A click in the program puts the cursor there.
    Edit,
    StopWriting,
    Save,
    /// The same as pressing this key.
    Key(KeyCode),
}

pub struct Hit {
    pub rect: Rect,
    pub act: Act,
}

/// Terminal capabilities, detected once at startup.
#[derive(Clone, Copy)]
pub struct Caps {
    pub color: bool,
    pub unicode: bool,
}

impl Caps {
    /// The same rules as every other command (term::color_allowed and
    /// term::unicode): `--no-color`, a non-empty `NO_COLOR` or `TERM=dumb`
    /// turn color off; a non-UTF-8 locale or `TERM=dumb` means ASCII.
    pub fn detect() -> Self {
        Self { color: crate::term::color_allowed(), unicode: crate::term::unicode() }
    }

    /// [`Caps::detect`] for a given environment and `--no-color` flag.
    #[cfg(test)]
    pub fn detect_in(env: crate::term::Env, no_color_flag: bool) -> Self {
        Self { color: crate::term::color_allowed_in(env, no_color_flag), unicode: crate::term::unicode_in(env) }
    }
}

pub struct LogEntry {
    /// Engine entries can be undone. User commands stay in the transcript.
    sequence: Option<u64>,
    /// "cmd" | "status" | "success" | "error" | "instr"
    pub kind: &'static str,
    pub text: String,
}

/// Where animations read the time. The live app uses the real clock. Unit
/// tests freeze it, so a frame shows every animation at its first instant
/// and never depends on how fast (or how busy) the machine running them is.
#[derive(Clone, Copy, Debug)]
pub enum Clock {
    Live,
    /// Only unit tests construct this one.
    #[cfg_attr(not(test), allow(dead_code))]
    Frozen(Instant),
}

impl Clock {
    pub fn now(self) -> Instant {
        match self {
            Clock::Live => Instant::now(),
            Clock::Frozen(at) => at,
        }
    }
}

/// The program `/use` replaced, for `/undo`.
struct Earlier {
    source: String,
    lang: Lang,
    file_name: String,
    file_path: Option<PathBuf>,
    xlen: u32,
    saved: Option<String>,
    typed: bool,
}

/// A translation that did not work out, while its popup is open.
pub struct Refused {
    pub to: Lang,
    pub why: code::Refusal,
    /// The languages that do work.
    others: Vec<Lang>,
}

/// Enter gives up on finding the next source line after this many cycles.
pub const LINE_LIMIT: u64 = 10_000;

/// The start screen, then the simulator itself.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Gate {
    Welcome,
    Done,
}

/// `/serve` hands the loaded program back to `main`, which starts the real
/// server once the alternate screen is torn down — the same `server::serve`
/// path `riscvsim serve <file>` takes, not a second copy of it.
#[derive(Clone, Debug)]
pub struct ServeRequest {
    pub source: String,
    pub file_name: String,
    pub port: Option<u16>,
    /// 32 or 64: an RV64 session opens in the page as RV64.
    pub xlen: u32,
}

pub struct App {
    pub caps: Caps,
    pub file_path: Option<PathBuf>,
    pub file_name: String,
    /// The program as its author wrote it, and in which language.
    pub source: String,
    pub lang: Lang,
    /// The RISC-V that runs for it.
    pub built: Built,
    /// Translations made so far, by language.
    translations: BTreeMap<Lang, Result<Translation, code::Refusal>>,
    /// Languages `/to` added to the views.
    added: Vec<Lang>,
    pub refused: Option<Refused>,
    earlier: Vec<Earlier>,
    /// The program as it was last saved or opened. `None`: never saved.
    saved: Option<String>,
    /// The left side is being written in.
    pub writing: bool,
    pub editor: Editor,
    /// The program and its view when the writing began.
    visit: Option<Visit>,
    /// The keyboard is on the right side. With `writing`, a change on the
    /// left still waits to be used.
    on_result: bool,
    /// The cycle the cursor left the code at.
    left_code_at: u64,
    /// The text that `built` and `translations` belong to: the last one
    /// that worked, while writing.
    good: Option<String>,
    /// The program was made by typing instructions, so its result is about
    /// the last one.
    typed: bool,
    /// Pasted text whose language has to be picked first.
    pub pasted: Option<String>,
    /// Unsaved work from last time that has not been opened.
    waiting_copy: Option<Unsaved>,
    /// The line of `good` that the right side is about.
    pub shown_line: usize,
    /// The languages the program being written can become.
    writing_langs: Vec<Lang>,
    /// When to translate what was typed, and when to keep a copy of it.
    check_due: Option<Instant>,
    copy_due: Option<Instant>,
    /// Where the copy goes. `None` in unit tests that do not ask for one.
    pub(super) copy_path: Option<PathBuf>,
    copy_written: bool,
    /// The input line is asking for a file name.
    pub naming: bool,
    /// The file to write over, while its popup is open.
    replacing: Option<PathBuf>,
    leaving: Option<Leaving>,
    /// True when `errors` are about something riscvsim leaves out.
    pub unsupported: bool,
    /// The first line drawn on the left, the columns scrolled past, and
    /// where its text begins, for clicks.
    pub source_view: (usize, usize, u16),
    /// For each row drawn on the left: its line, the first letter of the
    /// line that shows, and the empty columns before it.
    pub source_rows: Vec<(usize, usize, usize)>,
    /// The width that was asked for, before a program needed another.
    asked_xlen: u32,
    stack: Stack,
    /// The variables of the running function, with their values.
    pub variables: Vec<(String, i64)>,
    /// The view to go back to when stepping back from the end.
    view_before_end: Option<View>,
    /// The tab that Output took the place of when it opened by itself.
    view_before_output: Option<View>,
    /// The user chose a tab for this program, so none opens by itself.
    picked: bool,
    /// Where the text of the last step begins, and whether that step was one
    /// cycle. None when it printed nothing.
    pub fresh: Option<(usize, bool)>,
    pub code_scroll: Option<usize>,
    /// The first row drawn of the code or output on the right, and the last
    /// one it can begin with.
    pub code_rows: (usize, usize),
    /// The language picked with Tab in the examples list.
    example_lang: Option<Lang>,
    pub pipeline: Option<Machine>,
    pub snap: Option<Snapshot>,
    /// What Execute worked on this cycle, for the sentence.
    pub work: Option<Work>,
    /// The register to report when the program is done.
    pub answer: Option<u8>,
    /// How the program writes its registers.
    pub names: Names,
    /// Register width: 32, or 64 for `--xlen=64` and RV64 samples.
    pub xlen: u32,
    /// (addr, text) rows of the assembled program.
    pub listing: Vec<(u64, String)>,
    /// How the program goes when nothing interrupts it.
    pub trial: Trial,
    /// The rest of a long trial, until it is in.
    pub longer_trial: Option<Receiver<Trial>>,
    /// (line, message) of each problem when the program does not assemble.
    pub errors: Vec<(usize, String)>,
    pub log: Vec<LogEntry>,
    log_seen: u64,
    pub log_scroll: usize,
    pub view: View,
    pub running: bool,
    next_step_due: Option<Instant>,
    pub speed: Speed,
    /// Source line numbers (1-based) where a run pauses before fetching.
    pub breakpoints: std::collections::BTreeSet<usize>,
    /// Shown in place of the sentence until the next key: (text, "plain" | "err").
    pub notice: Option<(String, &'static str)>,
    pub reg_hex: bool,
    pub register_row: usize,
    pub register_last_row: usize,
    pub follow_register: Option<u8>,
    pub mem_addr: u64,
    /// Memory stays with the running function's variables until it is moved.
    mem_follow: bool,
    /// Manual scroll offset for the program; None = follow execution.
    pub src_scroll: Option<usize>,
    pub gate: Gate,
    /// The program behind the start screen was opened from it before.
    opened: bool,
    /// The first-time pages, in front of everything else.
    pub intro: Option<Intro>,
    /// Shared background release state used by the start screen and commands.
    pub update_status: crate::update::StatusSlot,
    /// A newer riscvsim on the PATH that this one hides, once it is looked up.
    pub newer_copy: std::sync::Arc<std::sync::Mutex<Option<String>>>,
    install_method: crate::doctor::InstallMethod,
    pub working_dir: String,
    /// The time animations (and the frames that show them) are drawn at.
    pub clock: Clock,
    /// When the start screen appeared, for the logo's one pass.
    pub launched: Instant,
    last_update_check: Instant,
    pub command_input: String,
    pub command_sel: usize,
    /// Earlier input lines, oldest first, and the one being recalled.
    pub history: Vec<String>,
    pub history_pos: Option<usize>,
    /// The popup that was asked for. See [`App::popup`] for the open one.
    asked: Option<Popup>,
    pub popup_sel: usize,
    /// Programs in the working directory, listed when "Open a file" opens.
    files: Vec<String>,
    pub help_open: bool,
    pub prefs: Prefs,
    /// Where `prefs` is kept. `None` in unit tests: nothing is written.
    pub(super) prefs_path: Option<PathBuf>,
    pub depth: Depth,
    /// The terminal has a light background, as far as anyone can tell.
    light_terminal: bool,
    /// Someone could tell.
    background_known: bool,
    /// Set when the event loop should ask the terminal for its background.
    pub ask_background: bool,
    pub hits: Vec<Hit>,
    pub pressed: Option<Act>,
    pub hover: Option<Act>,
    /// Where the program and the view were drawn, for the mouse wheel.
    pub rect_source: Rect,
    pub rect_view: Rect,
    /// What `/copy` last copied.
    pub copied: String,
    pub quit: bool,
    /// Set by /serve: quit the TUI, then serve this program from main.
    pub serve_request: Option<ServeRequest>,
}

impl App {
    pub fn new(
        file_path: Option<PathBuf>,
        source: String,
        file_name: String,
        start_screen: bool,
        update_status: crate::update::StatusSlot,
        install_method: crate::doctor::InstallMethod,
    ) -> Self {
        // Everything a frame reads from the machine it runs on: the
        // terminal's capabilities (TERM, LANG, NO_COLOR...), the clock and
        // the working directory. Unit tests get fixed values instead, so a
        // committed snapshot renders the same on every OS, terminal,
        // checkout path and runner speed.
        #[cfg(not(test))]
        let (prefs_path, copy_path, depth, colorfgbg) =
            (prefs::path(), prefs::copy_path(), crate::term::depth(), std::env::var("COLORFGBG").ok());
        #[cfg(test)]
        let (prefs_path, copy_path, depth, colorfgbg) = (None::<PathBuf>, None::<PathBuf>, Depth::Full, None::<String>);
        let prefs = prefs_path.as_deref().map(prefs::load).unwrap_or_default();
        let light_terminal = colorfgbg.as_deref().and_then(theme::light_in);
        #[cfg(not(test))]
        let (caps, clock, working_dir) = (
            Caps::detect(),
            Clock::Live,
            std::env::current_dir()
                .map(|path| path.display().to_string())
                .unwrap_or_else(|_| "working directory unavailable".into()),
        );
        #[cfg(test)]
        let (caps, clock, working_dir) =
            (Caps { color: true, unicode: true }, Clock::Frozen(Instant::now()), String::from("projects/riscv"));
        let welcome = file_path.is_none() || start_screen;
        let lang = Lang::of_file(&file_name).unwrap_or(Lang::Asm);
        Self {
            caps,
            file_path,
            file_name,
            names: Names::new(&source),
            lang,
            built: Built::default(),
            translations: BTreeMap::new(),
            added: Vec::new(),
            refused: None,
            earlier: Vec::new(),
            saved: Some(source.clone()),
            writing: false,
            editor: Editor::new(""),
            visit: None,
            on_result: false,
            left_code_at: 0,
            good: None,
            typed: false,
            pasted: None,
            waiting_copy: None,
            shown_line: 1,
            writing_langs: Vec::new(),
            check_due: None,
            copy_due: None,
            copy_path,
            copy_written: false,
            naming: false,
            replacing: None,
            leaving: None,
            unsupported: false,
            source_view: (0, 0, 0),
            source_rows: Vec::new(),
            asked_xlen: 32,
            stack: Stack::default(),
            variables: Vec::new(),
            view_before_end: None,
            view_before_output: None,
            picked: false,
            fresh: None,
            code_scroll: None,
            code_rows: (0, 0),
            example_lang: None,
            source,
            pipeline: None,
            snap: None,
            work: None,
            answer: None,
            xlen: 32,
            listing: Vec::new(),
            trial: Trial::default(),
            longer_trial: None,
            errors: Vec::new(),
            log: Vec::new(),
            log_seen: 0,
            log_scroll: 0,
            view: home_view(lang),
            running: false,
            next_step_due: None,
            speed: Speed::Normal,
            breakpoints: std::collections::BTreeSet::new(),
            notice: None,
            reg_hex: false,
            register_row: 0,
            register_last_row: 0,
            follow_register: None,
            mem_addr: first_address(lang),
            mem_follow: true,
            src_scroll: None,
            gate: if welcome { Gate::Welcome } else { Gate::Done },
            opened: false,
            intro: None,
            update_status,
            newer_copy: Default::default(),
            install_method,
            working_dir,
            clock,
            launched: clock.now(),
            last_update_check: Instant::now(),
            command_input: String::new(),
            command_sel: 0,
            history: Vec::new(),
            history_pos: None,
            asked: None,
            popup_sel: 0,
            files: Vec::new(),
            help_open: false,
            prefs,
            prefs_path,
            depth,
            light_terminal: light_terminal.unwrap_or(false),
            background_known: light_terminal.is_some(),
            ask_background: caps.color && prefs.theme == Theme::Auto && light_terminal.is_none(),
            hits: Vec::new(),
            pressed: None,
            hover: None,
            rect_source: Rect::default(),
            rect_view: Rect::default(),
            copied: String::new(),
            quit: false,
            serve_request: None,
        }
    }

    fn push_log(&mut self, kind: &'static str, text: String, sequence: Option<u64>) {
        self.log_scroll = 0;
        self.log.push(LogEntry { kind, text, sequence });
        if self.log.len() > 500 {
            self.log.drain(..self.log.len() - 500);
        }
    }

    /// Say something in place of the cycle's sentence, and keep it in the log.
    fn say(&mut self, text: impl Into<String>, tone: &'static str) {
        let text = text.into();
        self.push_log(if tone == "err" { "error" } else { "status" }, text.clone(), None);
        self.notice = Some((text, tone));
    }

    /// First assemble at launch: logs the invocation like a shell session.
    pub fn boot(&mut self) {
        self.asked_xlen = self.xlen;
        self.saved = Some(self.source.clone());
        if self.file_path.is_some() {
            let cmd = self.command_line(&self.file_name);
            self.push_log("cmd", cmd, None);
        }
        self.assemble();
        // Without a settings file nothing could remember that it was shown.
        if self.file_path.is_none() && self.prefs_path.is_some() && !self.prefs.welcome {
            self.start_intro();
        }
        let copy = self.copy_path.as_deref().and_then(prefs::read_copy).filter(|copy| copy.source != self.source);
        if copy.is_some() && self.file_path.is_some() {
            // A file was asked for by name, so it opens without a question.
            self.waiting_copy = copy;
            self.opened_as(format!("{} is open.", self.file_name));
            if let Some((text, _)) = &mut self.notice {
                text.push_str(" You also have unsaved work. Type /unsaved to open it.");
            }
        } else if copy.is_some() {
            self.asked = Some(Popup::Unsaved);
        }
    }

    /// Assemble the current source and stand at cycle 0.
    pub fn assemble(&mut self) {
        self.stop_running();
        self.register_row = 0;
        self.follow_register = None;
        self.src_scroll = None;
        self.notice = None;
        self.work = None;
        self.answer = None;
        self.translations.clear();
        self.variables.clear();
        self.view_before_end = None;
        self.code_scroll = None;
        self.log.retain(|entry| entry.sequence.is_none());
        self.log_seen = 0;
        self.errors.clear();
        self.trial = Trial::default();
        self.longer_trial = None;
        self.check_due = None;
        self.good = None;
        match self.make() {
            Ok((built, made)) => {
                self.take_built(built);
                self.listing = made.listing;
                let snap = made.machine.snapshot();
                self.stack = Stack::new(snap.registers[2]);
                self.snap = Some(snap);
                self.pipeline = Some(made.machine);
                self.start_trial();
                let n = self.listing.len();
                self.push_log(
                    "success",
                    format!("{}  {n} instruction{}", self.file_name, if n == 1 { "" } else { "s" }),
                    None,
                );
            }
            Err(errors) => {
                self.built = Built::default();
                self.names = Names::new("");
                self.pipeline = None;
                self.snap = None;
                self.listing.clear();
                for (line, message) in errors.iter().take(8) {
                    self.push_log("error", format!("line {line}: {message}"), None);
                }
                self.errors = errors;
            }
        }
    }

    /// Compile and assemble the source, or say what is wrong with it.
    fn make(&mut self) -> Result<(Built, crate::machine::Assembled), Vec<(usize, String)>> {
        self.unsupported = false;
        if self.lang == Lang::Asm && crate::server::has_xlen_marker(&self.source) {
            self.xlen = 64;
        }
        let width = if self.lang.compiled() { self.asked_xlen } else { self.xlen };
        let built = code::build(self.lang, &self.source, width).map_err(|(line, message)| {
            self.unsupported = code::unsupported(&message);
            let found = code::missing_end(&self.source, line, &message);
            vec![found.unwrap_or_else(|| (line, code::error_text(self.lang, &message)))]
        })?;
        match crate::machine::build(&built.asm, built.xlen) {
            Ok(made) => Ok((built, made)),
            Err(errors) => Err(errors.into_iter().map(|(line, text)| (line, crate::diag::refine_suggestion(&text))).collect()),
        }
    }

    /// The source works, and this is what runs for it.
    fn take_built(&mut self, built: Built) {
        self.built = built;
        self.xlen = self.built.xlen;
        self.names = Names::new(&self.built.asm);
        self.names.compiled = self.lang.compiled();
        self.good = Some(self.source.clone());
    }

    /// Count the program's cycles on a copy of it.
    fn start_trial(&mut self) {
        let Ok(copy) = crate::machine::build(&self.built.asm, self.xlen) else { return };
        let mut run = TrialRun { machine: copy.machine, names: Names::new(&self.built.asm), cycle: 0, trial: Trial::default() };
        if run.until(TRIAL_AT_ONCE) {
            self.trial = run.trial;
            return;
        }
        let (send, receive) = channel();
        self.longer_trial = Some(receive);
        std::thread::spawn(move || {
            run.until(FINISH_LIMIT);
            // Nobody listens any more once another program is open.
            let _ = send.send(run.trial);
        });
    }

    fn refresh_snapshot(&mut self) {
        let Some(p) = &self.pipeline else { return };
        let snap = p.snapshot();
        self.work = explain::work(p);
        self.answer = match snap.halted {
            true if self.typed => explain::last_written(p),
            true => explain::answer(p),
            false => None,
        };
        self.stack.follow(p);
        // Lines of finished instructions stream in while the program runs.
        for line in p.log_since(self.log_seen) {
            self.push_log(line.kind, line.text, Some(line.seq));
            self.log_seen = line.seq + 1;
        }
        self.follow_register = snap.view.reg_writes.last().map(|w| w.reg);
        if snap.halted {
            self.stop_running();
        }
        self.src_scroll = None; // re-follow execution after every step
        self.code_scroll = None;
        let (length, cycle) = self.snap.as_ref().map_or((0, 0), |s| (s.printed.len(), s.cycle));
        self.fresh = (snap.printed.len() > length && snap.cycle > cycle).then_some((length, snap.cycle == cycle + 1));
        if snap.printed.is_empty() {
            if let Some(view) = self.view_before_output.take().filter(|_| self.view == View::Output) {
                self.view = view;
            }
        } else if self.fresh.is_some() && !self.picked && self.view != View::Output {
            self.view_before_output = Some(self.view);
            self.view = View::Output;
        }
        // The end is about the answer, so show where it is.
        if snap.halted && self.lang.compiled() && self.view == View::Code(Lang::Asm) {
            self.view_before_end = Some(self.view);
            self.view = View::Registers;
        } else if !snap.halted {
            if let Some(view) = self.view_before_end.take().filter(|_| self.view == View::Registers) {
                self.view = view;
            }
        }
        self.snap = Some(snap);
        self.follow_memory();
        self.variables = match (self.current_asm(), &self.pipeline) {
            (Some((line, _)), Some(p)) => self.stack.variables(&self.built, line, p, &self.source),
            _ => Vec::new(),
        };
    }

    pub fn assembled(&self) -> bool {
        self.pipeline.is_some()
    }

    pub fn halted(&self) -> bool {
        self.snap.as_ref().map(|s| s.halted).unwrap_or(false)
    }

    pub fn can_step_back(&self) -> bool {
        self.snap.as_ref().map(|s| s.can_step_back).unwrap_or(false)
    }

    /// Does Enter move by source line, not by cycle?
    pub fn steps_by_line(&self) -> bool {
        self.lang.compiled()
    }

    pub fn can_step(&self) -> bool {
        self.assembled() && !self.halted()
    }

    /// Advance up to `cycles`. With `pausing`, stop at a breakpoint.
    fn advance(&mut self, cycles: u64, pausing: bool) {
        let Some(p) = &mut self.pipeline else { return };
        let mut hit = None;
        let pausing = pausing && !self.breakpoints.is_empty();
        // A line of C is reached when Execute gets to it: it may be fetched
        // on a wrong guess and never run.
        let mut coming: Option<(usize, u32)> = None;
        for cycle in 0..cycles {
            if p.halted() {
                break;
            }
            let before = p.fetch_pc();
            p.step_cycle();
            // The engine keeps its last 1,000 log lines.
            if cycle % 500 == 499 {
                self.stack.follow(p);
            }
            let pc = p.fetch_pc();
            if pausing && pc != before {
                let line = |pc| source_line(self.lang, &self.built, p.line_at(pc)?);
                let next = line(pc).filter(|at| self.breakpoints.contains(at));
                if !self.lang.compiled() {
                    hit = next;
                } else if let Some(at) = next.filter(|at| line(before) != Some(*at)) {
                    coming = Some((at, 8));
                }
            }
            if let Some((at, cycles)) = coming {
                let snap = p.snapshot();
                let now = snap.stages.iter().find(|s| s.name == "EX" && s.state == StageState::Normal).and_then(|s| s.line);
                hit = now.and_then(|now| source_line(self.lang, &self.built, now)).filter(|now| *now == at);
                coming = (cycles > 1).then_some((at, cycles - 1));
            }
            if hit.is_some() {
                break;
            }
        }
        self.notice = None;
        self.refresh_snapshot();
        if let Some(line) = hit.filter(|_| !self.halted()) {
            self.stop_running();
            self.say(format!("Paused before line {line}. Space keeps going."), "plain");
        }
    }

    pub fn step(&mut self, cycles: u64) {
        if self.can_step() {
            self.advance(cycles, false);
        }
    }

    /// Run until the instruction in Execute is from another source line.
    fn next_line(&mut self) {
        if !self.can_step() {
            return;
        }
        let start = self.current_line().map(|(line, _)| line);
        let Some(p) = &mut self.pipeline else { return };
        let line = |p: &Machine, pc| source_line(self.lang, &self.built, p.line_at(pc)?);
        // Reading all five stages is slow, so look only while a new line
        // that was fetched can be on its way to Execute.
        let mut look = 8;
        let mut found = false;
        for cycle in 0..LINE_LIMIT {
            p.step_cycle();
            if cycle % 500 == 499 {
                self.stack.follow(p);
            }
            found = p.halted();
            if line(p, p.fetch_pc()).is_some_and(|at| Some(at) != start) {
                look = 8;
            }
            if look > 0 && !found {
                look -= 1;
                let snap = p.snapshot();
                let at = snap.stages.iter().find(|s| s.name == "EX" && s.state == StageState::Normal).and_then(|s| s.line);
                found = at.and_then(|at| source_line(self.lang, &self.built, at)).is_some_and(|at| Some(at) != start);
            }
            if found {
                break;
            }
        }
        self.notice = None;
        self.refresh_snapshot();
        if !found {
            let at = start.map_or("This line".to_string(), |line| format!("Line {line}"));
            self.say(format!("{at} is still running after 10,000 cycles, so it paused. Enter keeps going."), "plain");
        }
    }

    /// Run to the end (or the next breakpoint) at once.
    pub fn finish(&mut self) {
        self.stop_running();
        if !self.can_step() {
            return;
        }
        self.advance(FINISH_LIMIT, true);
        // Everything up to the end is one step, so no line of it is new.
        self.fresh = None;
        if !self.halted() && self.notice.is_none() {
            self.say(format!("Still running after {FINISH_LIMIT} more cycles, so it paused. Space keeps going."), "plain");
        }
    }

    /// Does this line of the program become an instruction?
    fn has_instruction(&self, line: usize) -> bool {
        if self.lang.compiled() {
            return self.built.lines.contains(&Some(line));
        }
        let text = explain::code_part(self.source.lines().nth(line - 1).unwrap_or("")).trim();
        !(text.is_empty() || text.starts_with('.') || text.ends_with(':'))
    }

    /// The lines a run can pause before.
    fn pause_lines(&self) -> Vec<usize> {
        (1..=self.source.lines().count()).filter(|line| self.has_instruction(*line)).collect()
    }

    /// `/break LINE`: set a breakpoint, or remove the one that is there.
    fn toggle_breakpoint(&mut self, argument: &str) {
        let Some(line) = argument.parse::<usize>().ok().filter(|n| *n > 0) else {
            if self.pause_lines().is_empty() {
                self.say("This program has no line to pause on yet.", "err");
            } else {
                self.ask(Popup::Break);
            }
            return;
        };
        let empty = !self.has_instruction(line);
        if self.breakpoints.remove(&line) {
            self.say(format!("Removed the pause before line {line}."), "plain");
        } else if empty {
            self.say(format!("Line {line} has no instruction. Pick a line that has one."), "err");
        } else {
            self.breakpoints.insert(line);
            self.say(format!("A run now pauses before line {line}. Type /break {line} again to remove it."), "plain");
        }
    }

    fn set_speed(&mut self, argument: &str) {
        self.speed = match argument {
            "slow" => Speed::Slow,
            "normal" => Speed::Normal,
            "fast" => Speed::Fast,
            _ => return self.ask(Popup::Speed),
        };
        if self.running {
            self.next_step_due = Some(Instant::now());
        }
        let (label, n) = (self.speed.label(), self.speed.cycles_per_second());
        self.say(format!("Speed is {label}: {n} cycle{} a second.", if n == 1 { "" } else { "s" }), "plain");
    }

    fn set_theme(&mut self, argument: &str) {
        let Some(theme) = Theme::parse(argument) else {
            self.ask(Popup::Theme);
            return;
        };
        self.prefs.theme = theme;
        self.ask_background = self.caps.color && theme == Theme::Auto;
        self.remember(match theme {
            Theme::Auto => "The colors now follow your terminal.",
            Theme::Dark => "The colors now suit a dark background.",
            Theme::Light => "The colors now suit a light background.",
        });
    }

    fn set_motion(&mut self, argument: &str) {
        self.prefs.motion = match argument {
            "on" => true,
            "off" => false,
            _ => return self.ask(Popup::Motion),
        };
        self.remember(if self.prefs.motion { "The logo moves again." } else { "The logo now stays still." });
    }

    fn set_mouse(&mut self, argument: &str) {
        self.prefs.mouse = match argument {
            "on" => true,
            "off" => false,
            _ => return self.ask(Popup::Mouse),
        };
        self.remember(if self.prefs.mouse {
            "You can click here now. Hold Shift, Option or Fn to select text, depending on your terminal."
        } else {
            "The mouse selects text again."
        });
    }

    /// `/copy`: the program, or what is open on the right.
    fn copy(&mut self, argument: &str) {
        let text = match argument {
            "" | "left" => self.source.clone(),
            "right" => self.right_text(),
            _ => return self.say("Type /copy for the program, or /copy right for what is on the right.", "err"),
        };
        if text.trim().is_empty() {
            self.say("There is nothing to copy yet.", "err");
            return;
        }
        // Unit tests leave the clipboard of the machine they run on alone.
        #[cfg(not(test))]
        let done = super::copy::copy(&text, &mut std::io::stdout());
        #[cfg(test)]
        let done = std::io::Result::Ok(());
        match done {
            Ok(()) => {
                let n = text.lines().count();
                self.say(format!("Copied {n} line{}.", if n == 1 { "" } else { "s" }), "plain");
                self.copied = text;
            }
            Err(error) => self.say(format!("It could not be copied: {}.", crate::io_reason(&error)), "err"),
        }
    }

    /// The open view on the right, as text.
    fn right_text(&mut self) -> String {
        let row = |name: String, value: String| format!("{name:<12}{value}\n");
        match (self.view, &self.pipeline, &self.snap) {
            (View::Code(Lang::Asm), ..) if self.lang.compiled() => self.built.asm.clone(),
            (View::Code(lang), ..) => match self.translation(lang) {
                Some(Ok(done)) => done.text.clone(),
                _ => String::new(),
            },
            (View::Registers, _, Some(snap)) => {
                let shown = |v| if self.reg_hex { crate::run::hex(v, self.xlen) } else { snap.value(v) };
                snap.registers.iter().zip(0u8..).map(|(v, reg)| row(self.names.name(reg), shown(*v))).collect()
            }
            (View::Memory, Some(p), _) => {
                let rows = usize::from(self.rect_view.height.max(1));
                p.read_memory(self.mem_addr, rows * 4)
                    .chunks_exact(4)
                    .zip(0u64..)
                    .map(|(word, at)| {
                        let value = u64::from(u32::from_le_bytes([word[0], word[1], word[2], word[3]]));
                        let shown = if self.reg_hex { crate::run::hex(value, 32) } else { crate::machine::short_value(value, 32) };
                        row(crate::machine::addr(self.mem_addr.wrapping_add(at * 4)), shown)
                    })
                    .collect()
            }
            (View::Output, _, Some(snap)) => snap.printed.clone(),
            (View::Log, ..) => self.log.iter().map(|entry| format!("{}\n", entry.text)).collect(),
            _ => String::new(),
        }
    }

    /// Write the settings, when there is a place for them.
    fn keep_prefs(&self) -> Option<std::io::Result<()>> {
        self.prefs_path.as_deref().map(|path| prefs::save(path, self.prefs))
    }

    /// Keep the settings for the next session, and say what changed.
    fn remember(&mut self, done: &str) {
        match self.keep_prefs() {
            Some(Err(error)) => {
                let why = crate::io_reason(&error);
                self.say(format!("{done} It could not be saved for next time: {why}."), "err");
            }
            _ => self.say(done, "plain"),
        }
    }

    /// Draw with the colors for a light background?
    pub fn light(&self) -> bool {
        match self.prefs.theme {
            Theme::Auto => self.light_terminal,
            theme => theme == Theme::Light,
        }
    }

    /// The terminal's answer about its background. No answer changes nothing.
    pub fn saw_background(&mut self, light: Option<bool>) {
        self.background_known |= light.is_some();
        self.light_terminal = light.unwrap_or(self.light_terminal);
    }

    fn follow_memory(&mut self) {
        let first = self.current_asm().and_then(|(line, _)| self.stack.first_variable(&self.built, line));
        if let Some(first) = first.filter(|_| self.mem_follow) {
            self.mem_addr = first & !3;
        }
    }

    fn show_memory(&mut self, argument: &str) {
        let address = match argument {
            "" => Some(first_address(self.lang)),
            "data" => Some(DATA_BASE),
            "stack" => Some(STACK_VIEW),
            other => other.strip_prefix("0x").and_then(|hex| u64::from_str_radix(&hex.replace('_', ""), 16).ok()),
        };
        match address {
            Some(address) => {
                // Without an address, a compiled program shows its variables.
                self.mem_follow = argument.is_empty();
                self.mem_addr = address & !3;
                self.show(View::Memory);
                self.follow_memory();
            }
            None => self.say("Type /memory, /memory stack or an address such as /memory 0x10000000.", "err"),
        }
    }

    /// The line of the running RISC-V to point at, and whether it is
    /// waiting: the instruction in Execute, or the nearest one that is about
    /// to get there. Nothing has started at cycle 0.
    pub fn current_asm(&self) -> Option<(usize, bool)> {
        let snap = self.snap.as_ref().filter(|snap| !self.writing && !snap.halted && snap.cycle > 0)?;
        let waiting = explain::waiting(snap);
        let order: &[&str] = if waiting { &["ID"] } else { &["EX", "ID", "IF", "MEM", "WB"] };
        order
            .iter()
            .find_map(|name| snap.stages.iter().find(|s| s.name == *name && s.state == StageState::Normal)?.line)
            .map(|line| (line, waiting))
    }

    /// The same in the program on the left, where the engine knows it.
    pub fn current_line(&self) -> Option<(usize, bool)> {
        let (line, waiting) = self.current_asm()?;
        source_line(self.lang, &self.built, line).map(|line| (line, waiting))
    }

    /// What to say under the pipeline: (kind of cycle, text). Never empty.
    pub fn sentence(&self) -> (explain::Kind, String) {
        if self.writing && self.errors.is_empty() {
            return (explain::Kind::Plain, self.about_writing());
        }
        if let Some((line, message)) = self.errors.first() {
            let end = if message.ends_with(['.', '?', '!']) { "" } else { "." };
            let at = if *line > 0 { format!("Line {line}: ") } else { String::new() };
            return (explain::Kind::Error, format!("{at}{message}{end}"));
        }
        if let Some(text) = self.at_rest().and_then(|lang| self.about_translation(lang)) {
            return (explain::Kind::Plain, text);
        }
        match &self.snap {
            Some(snap) => {
                let mut names = self.names.clone();
                names.line = self.current_line().map(|(line, _)| line).filter(|_| self.lang.compiled());
                if self.lang.compiled() {
                    let line = snap.stages.iter().find(|s| s.name == "EX").and_then(|s| s.line);
                    names.variable = line.and_then(|line| code::variable_at(&self.built.asm, line, &self.source));
                }
                names.printed = self.fresh.and_then(|(from, one)| Some((snap.printed.get(from..)?.to_string(), one)));
                explain::plain(snap, &names, self.work.as_ref(), self.answer)
            }
            None => (explain::Kind::Start, "Type an instruction, or type /examples to pick a program.".into()),
        }
    }

    // -- languages -----------------------------------------------------

    /// The translation on the right, while the program has not started.
    pub fn at_rest(&self) -> Option<Lang> {
        match self.view {
            View::Code(lang) if lang != Lang::Asm && self.snap.as_ref().is_some_and(|s| s.cycle == 0) => Some(lang),
            _ => None,
        }
    }

    /// Is this translation as good as the program?
    fn about_translation(&self, lang: Lang) -> Option<String> {
        let (to, from) = (lang.name(), self.lang.name());
        Some(match self.translations.get(&lang)? {
            Err(why) => format!("This program can't become {to} yet. {}", why.text),
            Ok(done) => match done.verdict {
                Verdict::Same => format!("Same result. This {to} does what your {from} does. Type /use to edit and run it."),
                Verdict::Returns(value) => {
                    format!("This {to} does the same steps, but it returns {value}, not your program's answer. Type /use to edit and run it.")
                }
                Verdict::Unchecked => format!("This is your program in {to}. Type /use to edit and run it."),
                Verdict::Reading => format!("This {to} is for reading. Part of it has no exact form, so it cannot run."),
                Verdict::CopyOnly(what) => copy_only(lang, self.lang, what),
            },
        })
    }

    /// Translate to `to`, once.
    pub fn translation(&mut self, to: Lang) -> Option<&Result<Translation, code::Refusal>> {
        if to == self.lang {
            return None;
        }
        let Self { translations, lang, good, built, .. } = self;
        let source = good.as_ref()?;
        Some(translations.entry(to).or_insert_with(|| code::translate(*lang, to, source, built)))
    }

    /// The languages this program can become.
    fn others(&mut self) -> Vec<Lang> {
        Lang::ALL.into_iter().filter(|to| matches!(self.translation(*to), Some(Ok(_)))).collect()
    }

    /// Is this language on the right now, or did `/to` put it there?
    pub fn is_open(&self, lang: Lang) -> bool {
        self.view == View::Code(lang) || self.added.contains(&lang)
    }

    /// The views in the order Tab moves through them.
    pub fn views(&self) -> Vec<View> {
        if self.writing {
            // Until the text changes, the view from before is still right.
            let before = self.visit.as_ref().filter(|visit| !visit.covered && !self.rewritten()).map(|visit| visit.view);
            let langs: Vec<View> = self.writing_langs.iter().map(|lang| View::Code(*lang)).collect();
            return before.filter(|view| !langs.contains(view)).into_iter().chain(langs).collect();
        }
        let mut views = match self.lang {
            Lang::Asm => vec![View::Registers, View::Memory, View::Code(Lang::C)],
            _ => vec![View::Code(Lang::Asm), View::Registers, View::Memory],
        };
        views.extend(self.added.iter().map(|lang| View::Code(*lang)));
        if self.view == View::Output || self.snap.as_ref().is_some_and(|s| !s.printed.is_empty()) {
            views.push(View::Output);
        }
        // The log only has a tab while it is open.
        if self.view == View::Log {
            views.push(View::Log);
        }
        views
    }

    fn show(&mut self, view: View) {
        if let View::Code(lang) = view {
            self.translation(lang);
        }
        self.view_before_end = None;
        self.view_before_output = None;
        self.picked = true;
        self.code_scroll = None;
        self.view = view;
    }

    fn turn_view(&mut self, back: bool) {
        let views = self.views();
        if views.is_empty() {
            return;
        }
        let at = views.iter().position(|v| *v == self.view).unwrap_or(0);
        self.show(views[(at + if back { views.len() - 1 } else { 1 }) % views.len()]);
    }

    /// `/to LANG`
    fn show_in(&mut self, argument: &str) {
        if !self.assembled() {
            self.say("There is no program to translate yet. Fix the marked line first.", "err");
            return;
        }
        let Some(to) = Lang::parse(argument) else {
            self.ask(Popup::To);
            return;
        };
        if to == self.lang {
            self.say(format!("This program is already in {}.", to.name()), "plain");
            return;
        }
        if let Some(Err(why)) = self.translation(to) {
            let why = why.clone();
            // The RISC-V of a compiled program is already one of its views.
            let others = self.others().into_iter().filter(|lang| *lang != Lang::Asm).collect();
            self.ask(Popup::Refused);
            self.refused = Some(Refused { to, why, others });
            return;
        }
        if !self.views().contains(&View::Code(to)) {
            self.added.push(to);
        }
        self.show(View::Code(to));
    }

    /// `/use`: the translation on the right becomes the program.
    fn use_translation(&mut self) {
        let View::Code(to) = self.view else {
            self.say("Open a translation first, for example with /to c.", "err");
            return;
        };
        let from = self.lang;
        let done = match self.translation(to) {
            Some(Ok(Translation { verdict: Verdict::Reading, .. })) => {
                return self.say(format!("This {} is only for reading, so it cannot run.", to.name()), "err");
            }
            Some(Ok(Translation { verdict: Verdict::CopyOnly(what), .. })) => {
                let text = copy_only(to, from, what);
                return self.say(text, "err");
            }
            Some(Ok(done)) => done.clone(),
            _ => return self.say("There is no translation here to use.", "err"),
        };
        let stem = self.file_name.rsplit_once('.').map_or(self.file_name.as_str(), |(stem, _)| stem);
        let name = format!("{stem}.{}", to.ending());
        let xlen = if to == Lang::Asm { self.xlen } else { self.asked_xlen };
        // Work that was not saved is still not saved in another language.
        let saved = (!self.unsaved()).then(|| done.text.clone());
        let next = Earlier { source: done.text, lang: to, file_name: name, file_path: None, xlen, saved, typed: false };
        let before = self.swap_program(next);
        self.earlier.push(before);
        self.changed();
        self.say(format!("This {} is now your program. Type /edit to change it, or /undo to go back.", to.name()), "plain");
    }

    fn undo(&mut self) {
        match self.earlier.pop() {
            Some(before) => {
                self.swap_program(before);
                self.changed();
                self.say(format!("{} is back.", self.file_name), "plain");
            }
            None => self.say("There is nothing to undo.", "plain"),
        }
    }

    /// Make `next` the program, and return the one it replaces.
    fn swap_program(&mut self, next: Earlier) -> Earlier {
        let before = Earlier {
            source: std::mem::replace(&mut self.source, next.source),
            lang: std::mem::replace(&mut self.lang, next.lang),
            file_name: std::mem::replace(&mut self.file_name, next.file_name),
            file_path: std::mem::replace(&mut self.file_path, next.file_path),
            xlen: std::mem::replace(&mut self.xlen, next.xlen),
            saved: self.saved.take(),
            typed: self.typed,
        };
        self.clear_source_state();
        self.saved = next.saved;
        self.typed = next.typed;
        self.assemble();
        before
    }

    pub fn step_back(&mut self) {
        self.stop_running();
        self.notice = None;
        let Some(p) = &mut self.pipeline else { return };
        if p.step_back() {
            // Rewinding removes log lines; clamp our cursor.
            self.log_scroll = 0;
            self.log_seen = self.log_seen.min(p.log_seq());
            self.log.retain(|entry| entry.sequence.is_none_or(|n| n < self.log_seen));
            self.refresh_snapshot();
        }
    }

    /// Back to cycle 0. A program from a file is read again first, so the
    /// edit in your editor, `/restart` here loop works.
    pub fn restart(&mut self) {
        let mut edited = false;
        // Changes made here are never thrown away for what is in the file.
        if let Some(path) = self.file_path.as_ref().filter(|_| !self.unsaved()) {
            match std::fs::read_to_string(path) {
                Ok(source) => {
                    edited = source != self.source;
                    self.saved = Some(source.clone());
                    self.source = source;
                }
                Err(error) => {
                    self.stop_running();
                    let name = self.file_name.clone();
                    self.say(format!("Could not read {name} again: {}.", crate::io_reason(&error)), "err");
                    return;
                }
            }
        }
        let Some(p) = self.pipeline.as_mut().filter(|_| !edited) else {
            self.assemble();
            return;
        };
        p.reset();
        self.stack = Stack::new(p.snapshot().registers[2]);
        self.stop_running();
        self.notice = None;
        self.register_row = 0;
        self.log.retain(|entry| entry.sequence.is_none());
        self.log_seen = 0;
        self.refresh_snapshot();
    }

    pub fn toggle_run(&mut self) {
        if !self.assembled() {
            return;
        }
        self.notice = None;
        if self.halted() {
            self.restart();
            if !self.can_step() {
                return;
            }
        }
        if self.running {
            self.stop_running();
        } else {
            self.running = true;
            self.next_step_due = Some(Instant::now());
        }
    }

    fn stop_running(&mut self) {
        self.running = false;
        self.next_step_due = None;
    }

    /// How this session would be started from a shell, for the log.
    fn command_line(&self, file: &str) -> String {
        if self.xlen == 64 {
            format!("riscvsim tui --xlen=64 {file}")
        } else {
            format!("riscvsim tui {file}")
        }
    }

    /// Open an example, in `lang` when it is offered in that.
    pub fn load_example(&mut self, at: usize, lang: Option<Lang>) {
        let Some(example) = EXAMPLES.get(at) else { return };
        let lang = lang.filter(|lang| example.langs.contains(lang)).unwrap_or(example.lang);
        let source = if lang == example.lang {
            Some(example.source.to_string())
        } else {
            code::build(example.lang, example.source, example.xlen)
                .ok()
                .and_then(|built| code::translate(example.lang, lang, example.source, &built).ok())
                .map(|done| done.text)
        };
        let Some(source) = source else { return };
        self.file_path = None;
        self.file_name = format!("{}.{}", example.stem, lang.ending());
        self.source = source;
        self.lang = lang;
        self.xlen = example.xlen;
        self.earlier.clear();
        self.clear_source_state();
        self.assemble();
    }

    /// One of the five programs the lessons use.
    #[cfg(test)]
    pub fn load_sample(&mut self, at: usize) {
        self.load_example(if at == 4 { EXAMPLES.len() - 1 } else { at }, None);
    }

    /// The language example `at` opens in.
    pub fn example_opens_in(&self, at: usize) -> Lang {
        let example = &EXAMPLES[at];
        self.example_lang.filter(|lang| example.langs.contains(lang)).unwrap_or(example.lang)
    }

    /// `/examples factorial`
    fn open_example(&mut self, wanted: &str) {
        let wanted = wanted.to_lowercase();
        let named = |e: &super::samples::Example| e.stem == wanted || e.title.to_lowercase() == wanted;
        let close = |e: &super::samples::Example| e.stem.contains(&wanted) || e.title.to_lowercase().contains(&wanted);
        let at = EXAMPLES.iter().position(named).or_else(|| EXAMPLES.iter().position(close));
        match at {
            Some(at) => self.leave(Leaving::Example(at, None)),
            None => {
                let message = match crate::diag::closest(&wanted, EXAMPLES.iter().map(|e| e.stem)) {
                    Some(guess) => format!("There is no example called {wanted}. Did you mean /examples {guess}?"),
                    None => format!("There is no example called {wanted}. Type /examples to see them."),
                };
                self.say(message, "err");
            }
        }
    }

    pub(super) fn clear_source_state(&mut self) {
        self.saved = Some(self.source.clone());
        self.writing = false;
        self.visit = None;
        self.on_result = false;
        self.typed = false;
        self.pasted = None;
        self.good = None;
        self.built = Built::default();
        self.breakpoints.clear();
        self.view = home_view(self.lang);
        self.view_before_output = None;
        self.picked = false;
        self.added.clear();
        self.refused = None;
        self.mem_addr = first_address(self.lang);
        self.mem_follow = true;
    }

    fn load_path(&mut self, path: &str, run: bool) {
        let path = path.strip_prefix('"').and_then(|p| p.strip_suffix('"')).unwrap_or(path);
        self.leave(Leaving::File { path: PathBuf::from(path), shown: path.to_string(), run });
    }

    /// Open the program at `path`. Messages call it `shown`.
    fn open_file(&mut self, path: PathBuf, shown: &str, run: bool) {
        match std::fs::read_to_string(&path) {
            Ok(source) => {
                self.file_name = path
                    .file_name()
                    .map(|name| name.to_string_lossy().to_string())
                    .unwrap_or_else(|| path.display().to_string());
                self.lang = Lang::of_file(&self.file_name).unwrap_or(Lang::Asm);
                if self.lang == Lang::Asm {
                    self.xlen = if crate::server::has_xlen_marker(&source) { 64 } else { self.asked_xlen };
                }
                self.file_path = Some(path);
                self.source = source;
                self.earlier.clear();
                self.clear_source_state();
                self.assemble();
                if run && self.can_step() {
                    self.toggle_run();
                }
            }
            Err(error) => {
                self.say(format!("Could not read {shown}: {}.", crate::io_reason(&error)), "err");
            }
        }
    }

    /// Run a command. False when nothing is called that.
    fn execute_command(&mut self, input: &str) -> bool {
        // Split only once so spaces inside a path survive intact.
        let (command, arguments) = input[1..]
            .split_once(char::is_whitespace)
            .unwrap_or((&input[1..], ""));
        let arguments = arguments.trim();
        match command {
            "keys" | "help" => self.help_open = true,
            "home" => {
                self.stop_running();
                self.on_result = false;
                self.gate = Gate::Welcome;
            }
            "welcome" => {
                self.stop_running();
                self.start_intro();
            }
            "theme" => self.set_theme(arguments),
            "motion" => self.set_motion(arguments),
            "mouse" => self.set_mouse(arguments),
            "copy" => self.copy(arguments),
            "unsaved" => {
                if self.waiting_copy.is_none() {
                    self.waiting_copy = self.copy_path.as_deref().and_then(prefs::read_copy).filter(|copy| copy.source != self.source);
                }
                match &self.waiting_copy {
                    Some(_) => self.leave(Leaving::Copy),
                    None => self.say("There is no other unsaved work.", "plain"),
                }
            }
            "tour" => self.leave(Leaving::Tour),
            "new" => match Lang::parse(arguments) {
                Some(lang) => self.leave(Leaving::New(lang)),
                None => self.ask(Popup::New),
            },
            "edit" => match arguments.parse::<usize>() {
                Ok(line) => self.write(Some((line, 0))),
                Err(_) => self.write(None),
            },
            "language" => match Lang::parse(arguments) {
                Some(lang) => self.read_as(lang),
                None => self.ask(Popup::Language),
            },
            "save" => self.save(),
            "registers" | "regs" => self.show(View::Registers),
            "to" => self.show_in(arguments),
            "use" => self.use_translation(),
            "undo" => self.undo(),
            "memory" => self.show_memory(arguments),
            "log" => self.show(View::Log),
            "hex" => {
                self.reg_hex = !self.reg_hex;
                self.say(if self.reg_hex { "Numbers are shown in hex." } else { "Small numbers are shown in decimal." }, "plain");
            }
            "speed" => self.set_speed(arguments),
            "break" => self.toggle_breakpoint(arguments),
            "finish" => self.finish(),
            "step" => self.trigger(Act::Cycle),
            "back" => self.trigger(Act::Back),
            "open" if arguments.is_empty() => self.ask(Popup::Files),
            "open" => self.load_path(arguments, false),
            "doctor" => {
                self.view = View::Log;
                let latest = crate::update::latest_release_tag_cached();
                for line in crate::doctor::report_lines(env!("CARGO_PKG_VERSION"), latest) {
                    self.push_log("status", line, None);
                }
            }
            "run" if arguments.is_empty() => {
                if !self.running {
                    self.toggle_run();
                }
            }
            "run" => self.load_path(arguments, true),
            "demo" => {
                // No argument runs the first sample. /demo <n> picks one.
                let number = if arguments.is_empty() { Some(1) } else { arguments.parse::<usize>().ok() };
                match number.filter(|n| (1..=EXAMPLES.len()).contains(n)) {
                    Some(n) => self.leave(Leaving::Demo(n - 1)),
                    None => self.say(format!("Type /demo and a number from 1 to {}.", EXAMPLES.len()), "err"),
                }
            }
            "serve" => {
                if !self.assembled() {
                    self.say("There is no program to show yet. Type /examples to pick one.", "err");
                } else {
                    let port = match arguments
                        .strip_prefix("--port ")
                        .unwrap_or(arguments)
                        .trim()
                    {
                        "" => None,
                        number => match number.parse::<u16>() {
                            Ok(port) => Some(port),
                            Err(_) => {
                                self.say("Use /serve or /serve 8080.", "err");
                                return true;
                            }
                        },
                    };
                    let request = ServeRequest {
                        // The page runs RISC-V, so it gets the compiled program.
                        source: self.built.asm.clone(),
                        file_name: self.file_name.clone(),
                        port,
                        xlen: self.xlen,
                    };
                    self.leave(Leaving::Serve(request));
                }
            }
            "restart" | "reset" => self.restart(),
            "version" => {
                let local = env!("CARGO_PKG_VERSION");
                let from = self.install_method.label();
                let latest = self
                    .update_status
                    .lock()
                    .ok()
                    .and_then(|guard| guard.clone())
                    .filter(|status| status.update_available)
                    .map(|status| status.latest);
                self.say(
                    match latest {
                        Some(latest) => format!("This is riscvsim {local}, {from}. Version {latest} is out."),
                        None => format!("This is riscvsim {local}, {from}."),
                    },
                    "plain",
                );
            }
            "examples" if arguments.is_empty() => self.ask(Popup::Examples),
            "examples" => self.open_example(arguments),
            "exit" | "quit" => self.leave(Leaving::Quit),
            "" => {}
            unknown => {
                let known = COMMANDS.iter().chain(MORE).map(|c| c.name).chain(OLD_NAMES.iter().copied());
                let message = match crate::diag::closest(unknown, known) {
                    Some(guess) => format!("Unknown command /{unknown}. Did you mean /{guess}?"),
                    None => format!("Unknown command /{unknown}. Type / to see the commands."),
                };
                self.say(message, "err");
                return false;
            }
        }
        true
    }

    pub fn suggestions(&self) -> Vec<&'static Command> {
        if self.history_pos.is_some() || self.naming {
            return Vec::new();
        }
        let Some(prefix) = self.command_input.strip_prefix('/') else {
            return Vec::new();
        };
        commands::matching(prefix)
    }

    fn clear_input(&mut self) {
        self.command_input.clear();
        self.command_sel = 0;
        self.history_pos = None;
    }

    fn submit(&mut self) {
        let input = std::mem::take(&mut self.command_input);
        self.clear_input();
        if input.trim().is_empty() {
            return;
        }
        if self.history.last() != Some(&input) {
            self.history.push(input.clone());
        }
        // A command is about the program as it is on the left.
        self.apply_writing(true);
        let first = self.gate == Gate::Welcome;
        let opened = self.opened;
        self.dismiss_welcome();
        self.notice = None;
        self.push_log("cmd", input.trim().to_string(), None);
        // The example behind the start screen was never opened.
        let fine = if input.trim().starts_with('/') {
            self.execute_command(input.trim())
        } else {
            self.type_instruction(input.trim(), first && !opened && self.file_path.is_none())
        };
        if !fine {
            // A mistake stays, so that it can be fixed.
            self.command_input = input;
        }
        // A question asked on the start screen leaves it there until it is
        // answered. So do the first-time pages.
        if first && (self.asked.is_some() || self.intro.is_some()) {
            self.gate = Gate::Welcome;
            self.opened = opened;
        }
    }

    fn complete(&mut self, index: usize, submit: bool) {
        if let Some(cmd) = self.suggestions().get(index) {
            self.command_input = format!("/{}", cmd.name);
            self.command_sel = 0;
            if submit {
                self.submit();
            } else if cmd.needs.is_some() {
                self.command_input.push(' ');
            }
        }
    }

    /// Ctrl+P and Ctrl+N recall earlier input lines.
    fn recall(&mut self, older: bool) {
        let last = self.history.len();
        let pos = match (self.history_pos, older) {
            _ if last == 0 => return,
            (None, true) => last - 1,
            (None, false) => return,
            (Some(p), true) => p.saturating_sub(1),
            (Some(p), false) => p + 1,
        };
        if pos >= last {
            self.clear_input();
        } else {
            self.history_pos = Some(pos);
            self.command_input = self.history[pos].clone();
        }
    }

    fn type_char(&mut self, character: char) {
        self.stop_running();
        self.history_pos = None;
        self.command_sel = 0;
        self.command_input.push(character);
    }

    /// Keys while there is something in the input line.
    fn on_input_key(&mut self, key: KeyEvent) {
        let count = self.suggestions().len();
        match key.code {
            KeyCode::Up if count > 0 => self.command_sel = (self.command_sel + count - 1) % count,
            KeyCode::Down if count > 0 => self.command_sel = (self.command_sel + 1) % count,
            KeyCode::Tab if count > 0 => self.complete(self.command_sel, false),
            KeyCode::Enter if count > 0 => self.complete(self.command_sel, true),
            KeyCode::Enter => self.trigger(Act::Submit),
            KeyCode::Esc => self.trigger(Act::Cancel),
            KeyCode::Backspace => {
                self.history_pos = None;
                self.command_sel = 0;
                self.command_input.pop();
            }
            KeyCode::Char(character) => self.type_char(character),
            _ => {}
        }
    }

    pub fn dismiss_welcome(&mut self) {
        self.gate = Gate::Done;
        self.opened = true;
        self.popup_sel = 0;
    }

    // -- the first-time pages ------------------------------------------

    /// Show the two pages. Without color there is nothing to choose on the
    /// first one.
    pub(super) fn start_intro(&mut self) {
        let theme = self.prefs.theme;
        let sel = INTRO_THEMES.iter().position(|(choice, _)| *choice == theme).unwrap_or(0);
        self.intro = Some(Intro { page: if self.caps.color { 1 } else { 2 }, sel, theme });
        self.launched = self.clock.now();
    }

    /// The pages are over, or skipped: never show them again by themselves.
    fn end_intro(&mut self) {
        if let Some(intro) = self.intro.take() {
            self.prefs.theme = intro.theme;
            self.prefs.welcome = true;
            self.keep_prefs();
        }
    }

    /// Mark a choice of page 1. The whole page takes its colors at once.
    fn try_theme(&mut self, at: usize) {
        let Some(intro) = &mut self.intro else { return };
        intro.sel = at.min(INTRO_THEMES.len() - 1);
        self.prefs.theme = INTRO_THEMES[intro.sel].0;
        self.ask_background = self.prefs.theme == Theme::Auto && !self.background_known;
    }

    fn on_intro_key(&mut self, code: KeyCode) {
        let Some(Intro { page, sel, .. }) = self.intro else { return };
        match (code, page) {
            (KeyCode::Up, 1) => self.try_theme(sel.saturating_sub(1)),
            (KeyCode::Down, 1) => self.try_theme(sel + 1),
            (KeyCode::Enter, 1) => {
                self.try_theme(sel);
                self.intro = Some(Intro { page: 2, sel, theme: self.prefs.theme });
                self.keep_prefs();
            }
            (KeyCode::Left, 2) if self.caps.color => self.intro = self.intro.map(|intro| Intro { page: 1, ..intro }),
            (KeyCode::Enter | KeyCode::Esc, _) => self.end_intro(),
            (KeyCode::Char('/'), _) => {
                self.end_intro();
                // Unsaved work from last time is asked about first.
                if self.asked.is_none() {
                    self.trigger(Act::Browse);
                }
            }
            _ => {}
        }
    }

    // -- popups --------------------------------------------------------

    /// The open popup. The start screen asks its question until something
    /// else is asked or typed.
    pub fn popup(&self) -> Option<Popup> {
        if self.intro.is_some() {
            return None;
        }
        let start = self.gate == Gate::Welcome && self.command_input.is_empty() && !self.help_open;
        self.asked.or(start.then_some(Popup::Start))
    }

    fn ask(&mut self, popup: Popup) {
        self.stop_running();
        if popup == Popup::To {
            self.others();
        }
        if popup == Popup::Files {
            self.files = programs_in(&self.working_dir);
        }
        // A list of examples opens on the first real program.
        self.popup_sel = if popup == Popup::Examples { super::samples::PROCESSOR_EXAMPLES } else { 0 };
        self.example_lang = None;
        self.asked = Some(popup);
    }

    fn close_popup(&mut self) {
        self.asked = None;
        self.refused = None;
        self.replacing = None;
        self.pasted = None;
        self.popup_sel = 0;
    }

    /// What `popup` asks. The most common choice comes first.
    pub fn question(&self, popup: Popup) -> Question {
        let rows = |rows: &[(&str, &str)]| rows.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect();
        match popup {
            Popup::Start => {
                let first = match &self.file_path {
                    _ if self.opened => (format!("Continue {}", self.file_name), self.place()),
                    Some(_) => (format!("Step through {}", self.file_name), "from its first line".to_string()),
                    None => ("Step through an example".into(), "start here if you are new".into()),
                };
                let mut choices = vec![first];
                choices.extend::<Vec<_>>(rows(&[
                    ("Write my own code", "typed here or pasted"),
                    ("Open a file", "from this folder"),
                    ("Browse all commands", "everything it can do"),
                ]));
                Question {
                    title: "What would you like to do?".into(),
                    text: "Pick one to begin. You can change your mind at any time.".into(),
                    choices,
                }
            }
            Popup::Examples => Question {
                title: "Choose an example".into(),
                text: String::new(),
                choices: EXAMPLES.iter().map(|e| (e.title.to_string(), e.what.to_string())).collect(),
            },
            Popup::To => Question {
                title: "See it in another language".into(),
                text: "It opens on the right, beside your program.".into(),
                choices: Lang::ALL
                    .into_iter()
                    .filter(|to| matches!(self.translations.get(to), Some(Ok(_))))
                    .map(|to| (to.name().to_string(), if to == Lang::Asm { "what the processor runs" } else { "" }.to_string()))
                    .collect(),
            },
            Popup::Refused => match &self.refused {
                Some(refused) => Question {
                    title: format!("This program can't become {} yet", refused.to.name()),
                    text: refused.why.text.clone(),
                    choices: refused
                        .why
                        .line
                        .map(|line| format!("Edit line {line}"))
                        .into_iter()
                        .chain(refused.others.iter().map(|to| format!("See it in {} instead", to.name())))
                        .chain([format!("Stay in {}", self.lang.name())])
                        .map(|name| (name, String::new()))
                        .collect(),
                },
                None => Question { title: String::new(), text: String::new(), choices: vec![(String::new(), String::new())] },
            },
            Popup::Files => Question {
                title: "Open a file".into(),
                text: match self.files.len() {
                    0 => "There are no programs in this folder.".into(),
                    _ => "These programs are in this folder.".into(),
                },
                choices: self
                    .files
                    .iter()
                    .map(|name| (name.clone(), String::new()))
                    .chain([("Type a path".to_string(), "for a file somewhere else".to_string())])
                    .collect(),
            },
            Popup::Speed => Question {
                title: "Speed".into(),
                text: format!("How fast should Space play? It is {} now.", self.speed.label()),
                choices: rows(&[("Normal", "2 cycles a second"), ("Slow", "1 cycle a second"), ("Fast", "10 cycles a second")]),
            },
            Popup::Theme => Question {
                title: "Theme".into(),
                text: format!("Which colors suit your terminal? The theme is {} now.", self.prefs.theme.label()),
                choices: rows(&[("Auto", "match the terminal"), ("Dark", "for a dark background"), ("Light", "for a light background")]),
            },
            Popup::Motion => Question {
                title: "Movement".into(),
                text: format!("Should the logo move? It is {} now.", if self.prefs.motion { "on" } else { "off" }),
                choices: rows(&[("On", "it shows each cycle"), ("Off", "it stays still")]),
            },
            Popup::Mouse => Question {
                title: "Mouse".into(),
                text: format!("Should clicks work in riscvsim? They are {} now.", if self.prefs.mouse { "on" } else { "off" }),
                choices: rows(&[("On", "click tabs, lines and choices"), ("Off", "select text as in any other window")]),
            },
            Popup::Break => Question {
                title: "Pause before a line".into(),
                text: "A run stops when it gets there. Pick a line again to remove the pause.".into(),
                choices: self
                    .pause_lines()
                    .into_iter()
                    .map(|line| (format!("Line {line}"), self.source.lines().nth(line - 1).unwrap_or("").trim().to_string()))
                    .collect(),
            },
            Popup::New => Question {
                title: "What do you want to write?".into(),
                text: "You start with a short program that already works.".into(),
                choices: rows(&[
                    ("C", "the easiest one to compare with RISC-V"),
                    ("C++", "the parts it shares with C"),
                    ("Rust", "whole numbers, loops and functions"),
                    ("RISC-V", "the instructions themselves"),
                ]),
            },
            Popup::Language => Question {
                title: "Which language is this?".into(),
                text: match &self.pasted {
                    Some(_) => "What you pasted does not look like any of these four.".into(),
                    None => format!("It is read as {} now. The text stays as it is.", self.lang.name()),
                },
                choices: Lang::ALL.map(|lang| (lang.name().to_string(), String::new())).to_vec(),
            },
            Popup::Save => Question {
                title: format!("Save {} before you leave?", self.file_name),
                text: String::new(),
                choices: rows(&[("Save and leave", ""), ("Leave without saving", ""), ("Keep writing", "")]),
            },
            Popup::Replace => {
                let name = self.replacing.as_deref().and_then(std::path::Path::file_name).unwrap_or_default().to_string_lossy().to_string();
                let own = self.replacing == self.file_path;
                Question {
                    title: format!("Replace {name}?"),
                    text: if own { "The file has changed since you opened it here." } else { "There is already a file with this name." }.into(),
                    choices: rows(&[("Use another name", "keeps the file that is there"), ("Replace it", "what is in the file now is lost")]),
                }
            }
            Popup::Unsaved => Question {
                title: "Open your unsaved work?".into(),
                text: match self.copy_path.as_deref().and_then(prefs::read_copy) {
                    Some(copy) => format!("{} was not saved last time.", copy.name),
                    None => "Something was not saved last time.".into(),
                },
                choices: rows(&[("Open it", "go on where you stopped"), ("Start fresh", "the copy is kept for now")]),
            },
        }
    }

    /// Where the program stands, for the start screen.
    fn place(&self) -> String {
        match self.snap.as_ref().map(|snap| snap.cycle) {
            Some(0) => "from its first line".into(),
            Some(cycle) => format!("at cycle {cycle}"),
            None => "where you left it".into(),
        }
    }

    fn choose(&mut self, at: usize) {
        if self.intro.is_some() {
            return self.try_theme(at);
        }
        let Some(popup) = self.popup() else { return };
        let Some((name, _)) = self.question(popup).choices.into_iter().nth(at) else { return };
        if popup == Popup::Start {
            self.popup_sel = 0;
            match at {
                0 => self.dismiss_welcome(),
                1 => self.ask(Popup::New),
                2 => self.ask(Popup::Files),
                _ => self.trigger(Act::Browse),
            }
            return;
        }
        let opens = (popup == Popup::Examples).then(|| self.example_opens_in(at));
        let line = self.refused.as_ref().and_then(|refused| refused.why.line);
        let edit = line.filter(|_| at == 0);
        let other = self.refused.as_ref().and_then(|refused| refused.others.get(at.wrapping_sub(line.iter().count())).copied());
        let replacing = self.replacing.take();
        let pasted = self.pasted.take();
        self.close_popup();
        if popup == Popup::Unsaved && at > 0 {
            // The copy stays until something else is saved.
            return;
        }
        self.dismiss_welcome();
        self.notice = None;
        match popup {
            Popup::Examples => self.leave(Leaving::Example(at, opens)),
            Popup::To => self.show_in(&name),
            Popup::Refused => {
                if let Some(line) = edit {
                    self.write(Some((line, 0)));
                } else if let Some(to) = other {
                    self.show_in(to.word());
                }
            }
            Popup::Files if at < self.files.len() => {
                let path = PathBuf::from(&self.working_dir).join(&name);
                self.leave(Leaving::File { path, shown: name, run: false });
            }
            Popup::Files => self.command_input = "/open ".into(),
            Popup::Speed => self.set_speed(&name.to_lowercase()),
            Popup::Theme => self.set_theme(&name.to_lowercase()),
            Popup::Motion => self.set_motion(&name.to_lowercase()),
            Popup::Mouse => self.set_mouse(&name.to_lowercase()),
            Popup::Break => self.toggle_breakpoint(name.trim_start_matches("Line ")),
            Popup::New => self.leave(Leaving::New(Lang::ALL[at])),
            Popup::Language => match pasted {
                Some(text) => self.open_pasted(Lang::ALL[at], &text, format!("This opened as {}.", Lang::ALL[at].name())),
                None => self.read_as(Lang::ALL[at]),
            },
            Popup::Save => match at {
                0 => self.save(),
                1 => {
                    if let Some(next) = self.leaving.take() {
                        self.keep_copy();
                        self.go(next);
                    }
                }
                _ => {
                    self.leaving = None;
                    self.open_editor(None);
                }
            },
            Popup::Replace => match (at, replacing) {
                (1, Some(path)) => self.write_file(path),
                _ => self.ask_name(),
            },
            Popup::Unsaved => self.open_copy(),
            Popup::Start => {}
        }
    }

    /// Advance time-driven work and refresh the cached release check hourly.
    pub fn tick(&mut self) {
        if self.last_update_check.elapsed() >= Duration::from_secs(60 * 60) {
            crate::update::spawn_status_check(env!("CARGO_PKG_VERSION"), self.update_status.clone());
            self.last_update_check = Instant::now();
        }
        if let Some(trial) = self.longer_trial.as_ref().and_then(|rest| rest.try_recv().ok()) {
            self.trial = trial;
            self.longer_trial = None;
        }
        let now = Instant::now();
        if self.check_due.is_some_and(|due| now >= due) {
            self.check();
        }
        if self.copy_due.is_some_and(|due| now >= due) {
            self.keep_copy();
        }
        if self.running && self.next_step_due.is_some_and(|due| now >= due) {
            self.advance(1, true);
            if self.running {
                let period = 1000 / self.speed.cycles_per_second();
                self.next_step_due = Some(now + Duration::from_millis(period.into()));
            }
        }
    }

    /// True while the logo makes its one pass on the first screen.
    pub fn launching(&self) -> bool {
        let first = self.gate == Gate::Welcome || self.intro.is_some();
        self.prefs.motion && first && logo::launching(self.clock.now().duration_since(self.launched))
    }

    /// How long the event loop may sleep before the next frame is needed.
    pub fn tick_timeout(&self) -> Duration {
        let check = self.check_due.map(|due| due.saturating_duration_since(Instant::now()));
        let usual = Duration::from_millis(if self.running || self.launching() { 33 } else { 250 });
        check.map_or(usual, |check| check.min(usual))
    }

    // -- input ---------------------------------------------------------

    pub fn on_key(&mut self, key: KeyEvent) {
        // Both together are AltGr, which types { and [ on many keyboards.
        let command_key = key.modifiers.contains(KeyModifiers::CONTROL) != key.modifiers.contains(KeyModifiers::ALT);
        if let (KeyCode::Char(c), true) = (key.code, command_key) {
            if key.modifiers.contains(KeyModifiers::CONTROL) {
                self.on_control_key(c.to_ascii_lowercase());
            }
            return;
        }
        if self.intro.is_some() {
            return self.on_intro_key(key.code);
        }
        let typed = matches!(key.code, KeyCode::Char(c) if c != ' ');
        // The mouse wheel can arrive as these, so they close nothing.
        let moves = matches!(key.code, KeyCode::Up | KeyCode::Down | KeyCode::PageUp | KeyCode::PageDown | KeyCode::Home | KeyCode::End);
        if self.help_open {
            if moves {
                return;
            }
            self.help_open = false;
            if !typed || key.code == KeyCode::Char('?') {
                return;
            }
        }
        if let Some(popup) = self.popup() {
            let last = self.question(popup).choices.len().saturating_sub(1);
            match key.code {
                KeyCode::Up => self.popup_sel = self.popup_sel.saturating_sub(1),
                KeyCode::Down => self.popup_sel = (self.popup_sel + 1).min(last),
                KeyCode::Enter => self.trigger(Act::Choice(self.popup_sel)),
                KeyCode::Esc => self.trigger(Act::Cancel),
                KeyCode::Tab | KeyCode::BackTab if popup == Popup::Examples => {
                    let langs = EXAMPLES[self.popup_sel].langs;
                    let at = langs.iter().position(|l| *l == self.example_opens_in(self.popup_sel)).unwrap_or(0);
                    let by = if key.code == KeyCode::Tab { 1 } else { langs.len() - 1 };
                    self.example_lang = Some(langs[(at + by) % langs.len()]);
                }
                // The start screen is not in the way: these go on to the
                // program behind it. No other key moves that unseen.
                KeyCode::Right | KeyCode::Tab | KeyCode::BackTab | KeyCode::Char(' ') if popup == Popup::Start => {
                    self.dismiss_welcome();
                    self.on_program_key(key);
                }
                _ if popup == Popup::Start && !typed => {}
                _ if popup == Popup::Start => self.on_program_key(key),
                // These hold work that could be lost, so they want an answer.
                _ if matches!(popup, Popup::Save | Popup::Replace | Popup::Unsaved) => {}
                _ if typed && !self.writing => {
                    self.close_popup();
                    self.on_program_key(key);
                }
                _ => {}
            }
            return;
        }
        if self.naming || !self.command_input.is_empty() {
            self.on_input_key(key);
        } else {
            match self.side() {
                Side::Code => self.on_writing_key(key),
                Side::Result => self.on_result_key(key),
                Side::Stepping => self.on_program_key(key),
            }
        }
    }

    fn on_control_key(&mut self, c: char) {
        if self.intro.is_some() {
            if c == 'c' {
                self.end_intro();
                self.leave(Leaving::Quit);
            }
            return;
        }
        match c {
            // Pressed again at the question, it means it. The copy stays.
            'c' if self.asked == Some(Popup::Save) => {
                self.keep_copy();
                self.quit = true;
            }
            'c' => self.leave(Leaving::Quit),
            's' if self.asked.is_none() && self.gate == Gate::Done => self.save(),
            'p' | 'n' if self.asked.is_none() && !self.help_open && !self.naming && self.side() != Side::Code => {
                self.stop_running();
                self.recall(c == 'p');
            }
            'z' | 'y' if self.typing() => {
                if if c == 'z' { self.editor.undo() } else { self.editor.redo() } {
                    self.wrote();
                }
            }
            'u' if self.popup().is_none() => self.edit_input(|_| String::new()),
            // The word before the cursor, and the spaces after it.
            'w' if self.popup().is_none() => self.edit_input(|text| {
                let kept = text.trim_end();
                kept[..kept.rfind(char::is_whitespace).map_or(0, |at| at + 1)].to_string()
            }),
            _ => {}
        }
    }

    /// Change what is in the input line. Its cursor is always at the end.
    fn edit_input(&mut self, change: impl Fn(&str) -> String) {
        if !self.command_input.is_empty() && !self.help_open {
            self.command_input = change(&self.command_input);
            self.history_pos = None;
            self.command_sel = 0;
        }
    }

    // -- writing -------------------------------------------------------

    /// The side the keyboard is on, or goes back to from a popup.
    fn side(&self) -> Side {
        match (self.on_result, self.writing) {
            (true, _) => Side::Result,
            (_, true) => Side::Code,
            _ => Side::Stepping,
        }
    }

    /// The side that has the keyboard now, with nothing in front of it.
    pub fn keyboard(&self) -> Side {
        let free = !self.naming && !self.help_open && self.command_input.is_empty() && self.intro.is_none() && self.popup().is_none();
        if free { self.side() } else { Side::Stepping }
    }

    /// Is the keyboard writing the program?
    pub fn typing(&self) -> bool {
        self.keyboard() == Side::Code
    }

    /// Is the right side the one to show when there is room for one?
    pub fn on_result(&self) -> bool {
        self.on_result
    }

    /// Is the text on the left another one than when the writing began?
    fn rewritten(&self) -> bool {
        self.visit.as_ref().is_some_and(|visit| visit.source != self.source)
    }

    /// Shift+Tab: from stepping to the code, then to the result and back.
    fn switch_side(&mut self) {
        let cycle = self.snap.as_ref().map_or(0, |snap| snap.cycle);
        match self.side() {
            Side::Stepping => self.write(None),
            Side::Code => {
                self.left_code_at = cycle;
                // A change waits until it is run, or until Esc.
                if !self.rewritten() {
                    self.apply_writing(true);
                }
                self.on_result = true;
            }
            // The cursor is where it was, unless the program went on.
            Side::Result if self.writing || self.left_code_at == cycle => self.open_editor(None),
            Side::Result => self.write(None),
        }
    }

    /// Can `/use` take what is open on the right? The RISC-V of a compiled
    /// program is not a translation: it is what runs.
    pub fn usable(&mut self) -> bool {
        let View::Code(lang) = self.view else { return false };
        lang != Lang::Asm
            && matches!(
                self.translation(lang),
                Some(Ok(Translation { verdict: Verdict::Same | Verdict::Returns(_) | Verdict::Unchecked, .. }))
            )
    }

    /// Are the translations of an earlier text than the one on the left?
    pub fn behind(&self) -> bool {
        self.writing && !self.errors.is_empty()
    }

    /// Does the program differ from what is saved?
    pub fn unsaved(&self) -> bool {
        self.saved.as_ref() != Some(&self.source)
    }

    /// Something changed that a copy should be kept of.
    fn changed(&mut self) {
        self.copy_due.get_or_insert_with(|| Instant::now() + COPY_AFTER);
    }

    /// `/edit`: put the cursor in the program, at (line, column).
    fn write(&mut self, at: Option<(usize, usize)>) {
        let at = at.or_else(|| self.current_line().map(|(line, _)| (line, 0)));
        self.open_editor(at.or_else(|| self.errors.first().map(|(line, _)| ((*line).max(1), 0))));
    }

    /// Start writing. Without a place, the cursor is where it was.
    fn open_editor(&mut self, at: Option<(usize, usize)>) {
        self.stop_running();
        self.clear_input();
        self.dismiss_welcome();
        self.notice = None;
        self.on_result = false;
        if !self.writing {
            if self.editor.text() != self.source {
                self.editor = Editor::new(&self.source);
            }
            self.visit = Some(Visit {
                source: self.source.clone(),
                xlen: self.xlen,
                view: self.view,
                code_scroll: self.code_scroll,
                typed: false,
                covered: false,
            });
            self.writing = true;
            self.writing_langs = self.others();
        }
        if let Some((line, col)) = at {
            self.editor.go_to(line, col);
        }
        self.src_scroll = None;
        self.follow_cursor();
    }

    /// Open a view that is right for the text on the left. The one from
    /// before the change comes back when the change is taken back.
    fn pick_writing_view(&mut self) {
        let (views, rewritten) = (self.views(), self.rewritten());
        let Some(visit) = &mut self.visit else { return };
        if !rewritten && std::mem::take(&mut visit.covered) {
            self.view = visit.view;
            self.code_scroll = visit.code_scroll;
        } else if let (false, Some(first)) = (views.contains(&self.view), views.first()) {
            visit.covered = true;
            self.view = *first;
            self.code_scroll = None;
        }
    }

    /// The right side is about the cursor's line, but only while it is a
    /// translation of what is on the left.
    fn follow_cursor(&mut self) {
        if self.good.as_ref() == Some(&self.source) {
            self.shown_line = self.editor.cursor().0;
            // Only this view is about one line. Another one stays put.
            if self.shown_part().is_some() {
                self.code_scroll = None;
            }
        }
    }

    /// Esc on either side: back to stepping. A change is used, from cycle 0.
    fn stop_writing(&mut self) {
        self.notice = None;
        let changed = self.apply_writing(self.on_result);
        self.on_result = false;
        if changed && self.errors.is_empty() {
            self.say("Your change is in. Press Enter to run it from the start.", "plain");
        }
    }

    /// The writing is over. A program that is the same goes on where it was.
    /// One that changed is loaded at cycle 0: true. `stay` keeps the view.
    fn apply_writing(&mut self, stay: bool) -> bool {
        if !self.writing {
            return false;
        }
        let changed = self.rewritten();
        if !changed && self.visit.as_ref().is_some_and(|visit| visit.typed) {
            // What runs was made from the text in between.
            self.check();
        }
        self.writing = false;
        self.check_due = None;
        let Some(visit) = self.visit.take() else { return false };
        if !changed && !stay && visit.covered {
            self.view = visit.view;
        }
        let view = self.view;
        if !changed {
            if view == visit.view {
                self.code_scroll = visit.code_scroll;
            }
            self.keep_tab();
            return false;
        }
        let lines = |text: &str| text.lines().count();
        if lines(&visit.source) != lines(&self.source) {
            self.breakpoints.clear();
        }
        self.earlier.push(Earlier {
            source: visit.source,
            lang: self.lang,
            file_name: self.file_name.clone(),
            file_path: self.file_path.clone(),
            xlen: visit.xlen,
            saved: self.saved.clone(),
            typed: std::mem::take(&mut self.typed),
        });
        self.view_before_output = None;
        self.picked = stay && self.picked;
        self.view = if stay { view } else { home_view(self.lang) };
        self.assemble();
        self.keep_tab();
        true
    }

    /// A language that was opened while writing keeps its tab.
    fn keep_tab(&mut self) {
        if let (View::Code(lang), false) = (self.view, self.views().contains(&self.view)) {
            self.added.push(lang);
        }
    }

    /// The text changed: use it, and translate it when the typing stops.
    fn wrote(&mut self) {
        self.source = self.editor.text();
        if let Some(visit) = &mut self.visit {
            visit.typed = true;
        }
        self.pick_writing_view();
        self.check_due = Some(Instant::now() + TRANSLATE_AFTER);
        self.src_scroll = None;
        self.follow_cursor();
        self.changed();
    }

    /// Translate what was written. The last good right side stays when it
    /// does not work.
    pub(super) fn check(&mut self) {
        self.check_due = None;
        if !self.writing {
            return;
        }
        // The text in between may have asked for 64 bits.
        if let Some(visit) = self.visit.as_ref().filter(|visit| visit.source == self.source) {
            self.xlen = visit.xlen;
        }
        match self.make() {
            Ok((built, made)) => {
                self.errors.clear();
                self.translations.clear();
                self.take_built(built);
                self.listing = made.listing;
                self.writing_langs = self.others();
                self.pick_writing_view();
                self.follow_cursor();
            }
            Err(errors) => self.errors = errors,
        }
    }

    /// What the right side shows while writing.
    fn about_writing(&self) -> String {
        if self.on_result {
            return "Your change is not running yet. Press Enter to run it from the start.".into();
        }
        let View::Code(to) = self.view else {
            return match &self.snap {
                Some(snap) if snap.cycle > 0 => format!("Change the program here. Press Esc to go back to cycle {}.", snap.cycle),
                _ => "Write the program here.".into(),
            };
        };
        let (to, line) = (to.name(), self.shown_line);
        match self.shown_part() {
            Some(true) => format!("It works. The right side shows line {line} in {to}, and changes as you type."),
            Some(false) => format!("It works. Line {line} needs no {to} of its own."),
            None => format!("It works. The right side shows all of it in {to}, and changes as you type."),
        }
    }

    /// Does the right side show only the cursor's line, and is there any
    /// RISC-V for it? `None` when it shows the whole program.
    pub fn shown_part(&self) -> Option<bool> {
        let part = self.writing && !self.on_result && self.view == View::Code(Lang::Asm);
        part.then(|| self.built.lines.contains(&Some(self.shown_line)))
    }

    fn on_writing_key(&mut self, key: KeyEvent) {
        self.notice = None;
        let page = self.rect_source.height.max(2) as isize - 1;
        let before = self.editor.text();
        match key.code {
            KeyCode::Esc => return self.stop_writing(),
            KeyCode::Tab => return self.turn_view(false),
            KeyCode::BackTab => return self.switch_side(),
            KeyCode::Char(c) => self.editor.type_char(c),
            KeyCode::Enter => self.editor.enter(),
            KeyCode::Backspace => self.editor.backspace(),
            KeyCode::Delete => self.editor.delete(),
            KeyCode::Left => self.editor.left(),
            KeyCode::Right => self.editor.right(),
            KeyCode::Up => self.editor.down(-1),
            KeyCode::Down => self.editor.down(1),
            KeyCode::Home => self.editor.home(),
            KeyCode::End => self.editor.end(),
            KeyCode::PageUp => self.editor.down(-page),
            KeyCode::PageDown => self.editor.down(page),
            _ => return,
        }
        if self.editor.text() != before {
            self.wrote();
        }
        self.src_scroll = None;
        self.follow_cursor();
    }

    /// Text pasted into the terminal.
    pub fn on_paste(&mut self, text: &str) {
        let text = editor::clean(text);
        let text = text.trim_matches('\n');
        if text.trim().is_empty() || matches!(self.asked, Some(Popup::Save | Popup::Replace | Popup::Unsaved)) {
            return;
        }
        let many = text.lines().filter(|line| !line.trim().is_empty()).count() > 1;
        if self.naming {
            self.command_input.push_str(text.lines().next().unwrap_or("").trim());
            return;
        }
        self.help_open = false;
        self.end_intro();
        if self.side() == Side::Code && self.asked.is_none() {
            // A whole program takes the place of the one to start from.
            let fresh = self.source == code::starter(self.lang) && many && code::whole_program(text);
            let guess = code::guess(text);
            if fresh && guess != Some(self.lang) && !(self.lang == Lang::Cpp && guess == Some(Lang::C)) {
                self.go(Leaving::Paste(text.to_string()));
            } else {
                self.notice = None;
                if fresh {
                    self.editor.replace(&format!("{text}\n"));
                } else {
                    self.editor.paste(text);
                }
                self.wrote();
            }
            return;
        }
        if many || text.contains("main(") {
            self.close_popup();
            self.clear_input();
            self.leave(Leaving::Paste(text.to_string()));
            return;
        }
        self.close_popup();
        for c in text.trim().chars() {
            self.type_char(c);
        }
    }

    /// Open a new program. `saved` is what it counts as saved.
    fn open_new(&mut self, lang: Lang, name: String, source: String, saved: Option<String>) {
        self.stop_running();
        self.file_path = None;
        self.file_name = name;
        self.source = source;
        self.lang = lang;
        self.xlen = self.asked_xlen;
        self.earlier.clear();
        self.clear_source_state();
        self.saved = saved;
        self.assemble();
    }

    fn open_pasted(&mut self, lang: Lang, text: &str, how: String) {
        self.dismiss_welcome();
        self.open_new(lang, format!("pasted.{}", lang.ending()), format!("{text}\n"), None);
        self.changed();
        self.opened_as(how);
    }

    /// The text on the left was in another language.
    fn read_as(&mut self, lang: Lang) {
        if lang != self.lang {
            let stem = self.file_name.rsplit_once('.').map_or(self.file_name.as_str(), |(stem, _)| stem);
            let next = Earlier {
                source: self.source.clone(),
                lang,
                file_name: format!("{stem}.{}", lang.ending()),
                file_path: None,
                xlen: self.asked_xlen,
                saved: self.saved.clone(),
                typed: false,
            };
            let before = self.swap_program(next);
            self.earlier.push(before);
            self.changed();
        }
        self.opened_as(format!("This is read as {} now.", lang.name()));
    }

    /// Say how the program was opened, and what is wrong with it.
    fn opened_as(&mut self, how: String) {
        if self.errors.is_empty() {
            self.say(how, "plain");
        } else {
            let problem = self.sentence().1;
            self.say(format!("{how} {problem}"), "err");
        }
    }

    /// Add one typed instruction to the program and run it. `fresh` starts
    /// a new program with it. False when it has to be fixed first.
    fn type_instruction(&mut self, typed: &str, fresh: bool) -> bool {
        if !fresh && self.lang.compiled() {
            self.say("Instructions can be typed only in a RISC-V program. Type /new asm to start one.", "err");
            return true;
        }
        if let (false, Some((line, _))) = (fresh, self.errors.first()) {
            self.say(format!("Line {line} has to be fixed first. Type /edit {line} to change it."), "err");
            return false;
        }
        let word = typed.split_whitespace().next().unwrap_or("");
        if commands::COMMANDS.iter().chain(MORE).any(|c| c.name == typed) {
            self.say(format!("{word} is not an instruction. Did you mean /{word}?"), "err");
            return false;
        }
        let typed = typed.replace('\t', " ");
        let (source, line) = code::with_instruction(if fresh { "" } else { &self.source }, &typed);
        let xlen = if fresh { self.asked_xlen } else { self.xlen };
        if let Err(errors) = crate::machine::build(&source, xlen) {
            let message = errors.into_iter().next().map_or_else(String::new, |(_, message)| message);
            self.say(crate::diag::typed_mistake(&message), "err");
            return false;
        }
        if fresh {
            self.open_new(Lang::Asm, "scratch.s".into(), source, None);
            self.typed = true;
        } else {
            let next = Earlier {
                source,
                lang: Lang::Asm,
                file_name: self.file_name.clone(),
                file_path: self.file_path.clone(),
                xlen,
                saved: self.saved.clone(),
                typed: true,
            };
            let pauses = std::mem::take(&mut self.breakpoints);
            let before = self.swap_program(next);
            self.breakpoints = pauses;
            self.earlier.push(before);
        }
        self.changed();
        // The program runs from its start to here again, so every register
        // is as it was when the new instruction gets its turn.
        // Fetching it is not enough: that can be a wrong guess.
        let mut reached = false;
        if let Some(p) = &mut self.pipeline {
            let (mut look, mut looks) = (0, 0);
            for cycle in 0..FINISH_LIMIT {
                if p.halted() {
                    break;
                }
                if p.line_at(p.fetch_pc()) == Some(line) {
                    look = 12;
                }
                p.step_cycle();
                if look > 0 && !reached && looks < 20_000 {
                    (look, looks) = (look - 1, looks + 1);
                    let snap = p.snapshot();
                    reached = snap.stages.iter().any(|s| matches!(s.name.as_ref(), "MEM" | "WB") && s.state == StageState::Normal && s.line == Some(line));
                }
                if cycle % 500 == 499 {
                    self.stack.follow(p);
                }
            }
        }
        self.refresh_snapshot();
        if !self.halted() {
            let there = if reached { "" } else { &format!(" It has not come to line {line} yet.") };
            self.say(format!("Still running after {FINISH_LIMIT} cycles, so it paused.{there} Space keeps going."), "plain");
        } else if !reached {
            self.say(format!("It is line {line} now, but the program ends before it gets there."), "plain");
        }
        true
    }

    // -- saving --------------------------------------------------------

    /// Do `next`, but ask first when that would lose something.
    fn leave(&mut self, next: Leaving) {
        if self.unsaved() {
            self.help_open = false;
            self.naming = false;
            self.clear_input();
            self.leaving = Some(next);
            self.ask(Popup::Save);
        } else {
            self.go(next);
        }
    }

    fn go(&mut self, next: Leaving) {
        self.leaving = None;
        match next {
            Leaving::Quit => self.quit = true,
            Leaving::Example(at, lang) => self.load_example(at, lang),
            Leaving::Demo(at) => {
                self.load_example(at, None);
                self.toggle_run();
            }
            Leaving::Tour => {
                self.stop_running();
                self.load_example(0, None);
                self.launched = self.clock.now();
                self.gate = Gate::Welcome;
                self.opened = false;
            }
            Leaving::File { path, shown, run } => self.open_file(path, &shown, run),
            Leaving::New(lang) => {
                self.dismiss_welcome();
                let text = code::starter(lang);
                self.open_new(lang, format!("program.{}", lang.ending()), text.into(), Some(text.into()));
                // On the line with the 5, ready to change it.
                let line = text.lines().position(|line| line.contains(" 5")).map_or(1, |at| at + 1);
                self.write(Some((line, usize::MAX)));
                // Beside a new program is what it becomes in another language.
                if let (Some(first), Some(visit), View::Registers) = (self.writing_langs.first(), &mut self.visit, self.view) {
                    visit.covered = true;
                    self.view = View::Code(*first);
                }
            }
            Leaving::Paste(text) => match code::guess(&text) {
                Some(lang) => {
                    let how = format!("This looks like {}, so it opened as {0}. Type /language to change that.", lang.name());
                    self.open_pasted(lang, &text, how);
                }
                // The program that is open stays until there is an answer.
                None => {
                    self.ask(Popup::Language);
                    self.pasted = Some(text);
                }
            },
            Leaving::Copy => {
                if let Some(copy) = self.waiting_copy.take() {
                    self.dismiss_welcome();
                    self.open_unsaved(copy);
                }
            }
            Leaving::Serve(request) => {
                self.serve_request = Some(request);
                self.quit = true;
            }
        }
    }

    /// Ctrl+S. A program without a file needs a name first.
    fn save(&mut self) {
        self.stop_running();
        let Some(path) = self.file_path.clone() else {
            self.ask_name();
            return;
        };
        // The file may have been changed somewhere else in the meantime.
        let there = std::fs::read(&path).ok();
        if there.is_some_and(|there| self.saved.as_ref().map(String::as_bytes) != Some(&there[..]) && there != self.source.as_bytes()) {
            self.replacing = Some(path);
            self.ask(Popup::Replace);
            return;
        }
        self.write_file(path);
    }

    fn ask_name(&mut self) {
        self.notice = None;
        self.naming = true;
        self.history_pos = None;
        self.command_input = self.file_name.clone();
    }

    /// Enter on the file name.
    fn take_name(&mut self) {
        let typed = self.command_input.trim().trim_matches('"').to_string();
        if typed.is_empty() {
            return;
        }
        let mut name = typed;
        let ending = self.lang.ending();
        match Lang::of_file(&name) {
            Some(lang) if lang != self.lang => {
                self.say(format!("A {} program needs a name that ends in .{ending}.", self.lang.name()), "err");
                return;
            }
            Some(_) => {}
            None => name = format!("{}.{ending}", name.trim_end_matches('.')),
        }
        let path = PathBuf::from(&self.working_dir).join(&name);
        if path.is_dir() {
            self.say(format!("{name} is a folder. Type another name."), "err");
            return;
        }
        self.command_input = name;
        if path.exists() {
            self.replacing = Some(path);
            self.naming = false;
            self.clear_input();
            self.ask(Popup::Replace);
            return;
        }
        self.write_file(path);
    }

    fn write_file(&mut self, path: PathBuf) {
        let name = path.file_name().unwrap_or_default().to_string_lossy().to_string();
        if let Err(error) = std::fs::write(&path, &self.source) {
            // Still not saved, so whatever was waiting for it is off.
            self.leaving = None;
            self.say(format!("Could not save {name}: {}.", crate::io_reason(&error)), "err");
            return;
        }
        self.naming = false;
        self.clear_input();
        for before in &mut self.earlier {
            if before.file_path == self.file_path && before.lang == self.lang {
                before.file_path = Some(path.clone());
                before.file_name = name.clone();
                before.saved = Some(self.source.clone());
            }
        }
        self.file_path = Some(path);
        self.file_name = name;
        self.saved = Some(self.source.clone());
        self.copy_due = None;
        if let Some(copy) = self.copy_path.clone() {
            self.drop_copy(&copy);
        }
        self.copy_written = false;
        self.say(format!("Saved {}.", self.file_name), "plain");
        if let Some(next) = self.leaving.take() {
            self.go(next);
        }
    }

    /// The copy is not needed any more. Work from last time that nobody has
    /// opened yet goes back in its place.
    fn drop_copy(&self, path: &std::path::Path) {
        let _ = match &self.waiting_copy {
            Some(waiting) => prefs::keep_copy(path, waiting),
            // There may be none, and that is as good.
            None => std::fs::remove_file(path),
        };
    }

    /// Write the copy of unsaved work, or take it away when what is here is
    /// saved after all.
    pub(super) fn keep_copy(&mut self) {
        self.copy_due = None;
        let Some(path) = self.copy_path.clone() else { return };
        if !self.unsaved() {
            if std::mem::take(&mut self.copy_written) {
                self.drop_copy(&path);
            }
            return;
        }
        let work = Unsaved {
            name: self.file_name.clone(),
            lang: self.lang,
            xlen: self.xlen,
            file: self.file_path.as_ref().map(|path| std::path::absolute(path).unwrap_or_else(|_| path.clone())),
            source: self.source.clone(),
        };
        match prefs::keep_copy(&path, &work) {
            Ok(()) => self.copy_written = true,
            Err(error) => self.say(format!("A copy of your work could not be kept: {}. Press Ctrl+S to save it.", crate::io_reason(&error)), "err"),
        }
    }

    fn open_copy(&mut self) {
        let Some(copy) = self.copy_path.as_deref().and_then(prefs::read_copy) else {
            self.say("The copy could not be read.", "err");
            return;
        };
        self.open_unsaved(copy);
    }

    fn open_unsaved(&mut self, copy: Unsaved) {
        self.open_new(copy.lang, copy.name, copy.source, None);
        self.file_path = copy.file;
        self.copy_written = true;
        if self.lang == Lang::Asm && copy.xlen != self.xlen {
            self.xlen = copy.xlen;
            self.assemble();
        }
        self.opened_as("Your work is back. Press Ctrl+S to save it.".into());
    }

    /// Keys while the input line is empty and nothing is open.
    fn on_program_key(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Enter => self.trigger(Act::Step),
            KeyCode::Right => self.trigger(Act::Cycle),
            KeyCode::BackTab => self.switch_side(),
            KeyCode::Left => self.trigger(Act::Back),
            KeyCode::Char(' ') => self.trigger(Act::RunPause),
            KeyCode::Tab => self.trigger(Act::NextView),
            KeyCode::Char('?') => self.trigger(Act::Help),
            KeyCode::Char(character) => self.type_char(character),
            KeyCode::Up => self.scroll_view(-1),
            KeyCode::Down => self.scroll_view(1),
            KeyCode::PageUp => self.scroll_view(-(self.rect_view.height.max(2) as isize - 1)),
            KeyCode::PageDown => self.scroll_view(self.rect_view.height.max(2) as isize - 1),
            KeyCode::Esc => self.notice = None,
            _ => {}
        }
    }

    /// Keys on the right side, with the input line empty.
    fn on_result_key(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Esc => self.trigger(Act::StopWriting),
            KeyCode::Left => self.turn_view(true),
            KeyCode::Right => self.turn_view(false),
            KeyCode::Home => self.scroll_to_end(false),
            KeyCode::End => self.scroll_to_end(true),
            KeyCode::Enter | KeyCode::Char(' ') => {
                self.apply_writing(true);
                self.on_program_key(key);
            }
            _ => self.on_program_key(key),
        }
    }

    /// What can be clicked now. Outside of a popup nothing can: it closes
    /// with Esc, or with a choice.
    fn hit_at(&self, x: u16, y: u16) -> Option<Act> {
        let inside = |act: &Act| match act {
            Act::Choice(_) | Act::Opens(_) | Act::Cancel => self.popup().is_some(),
            _ => false,
        };
        let listed = |act: &Act| matches!(act, Act::Command(_) | Act::Submit | Act::Cancel);
        let pos = Position { x, y };
        self.hits
            .iter()
            .rev() // overlays are pushed last and win
            .find(|h| h.rect.contains(pos))
            .map(|h| h.act)
            .filter(|act| {
                if self.help_open {
                    *act == Act::Help
                } else if self.popup().is_some() {
                    inside(act)
                } else {
                    self.suggestions().is_empty() || listed(act)
                }
            })
    }

    pub fn on_mouse(&mut self, me: MouseEvent) {
        let hit = self.hit_at(me.column, me.row);
        match me.kind {
            MouseEventKind::Moved => self.hover = hit,
            MouseEventKind::Down(MouseButton::Left) => {
                self.pressed = hit;
                if self.pressed == Some(Act::Edit) {
                    // The cursor goes where the button went down.
                    let (top, left, x) = self.source_view;
                    let row = usize::from(me.row.saturating_sub(self.rect_source.y));
                    // Below the last line there are no rows.
                    let (line, first, indent) = self.source_rows.get(row).copied().unwrap_or((top + row + 1, left, 0));
                    let col = first + usize::from(me.column.saturating_sub(x)).saturating_sub(indent);
                    self.pressed = None;
                    if !self.naming {
                        self.write(Some((line, col)));
                    }
                }
            }
            MouseEventKind::Up(MouseButton::Left) => {
                if let Some(act) = self.pressed.take().filter(|act| hit == Some(*act)) {
                    self.trigger(act);
                }
            }
            MouseEventKind::ScrollUp => self.scroll_at(-3, me.column, me.row),
            MouseEventKind::ScrollDown => self.scroll_at(3, me.column, me.row),
            _ => {}
        }
    }

    /// Scroll the view on the right by `rows`, down when positive.
    fn scroll_view(&mut self, rows: isize) {
        match self.view {
            View::Registers => {
                self.follow_register = None;
                self.register_row = self.register_row.saturating_add_signed(rows).min(self.register_last_row);
            }
            View::Memory => {
                self.mem_follow = false;
                self.mem_addr = self.mem_addr.saturating_add_signed(rows as i64 * 4);
            }
            View::Log => self.log_scroll = self.log_scroll.saturating_add_signed(-rows),
            // On from what is in sight, also when that followed the program.
            View::Code(_) | View::Output => {
                let (top, last) = self.code_rows;
                self.code_scroll = Some(self.code_scroll.unwrap_or(top).saturating_add_signed(rows).min(last));
            }
        }
    }

    /// Home and End: the first rows of the view on the right, or the last.
    fn scroll_to_end(&mut self, end: bool) {
        match self.view {
            View::Registers => {
                self.follow_register = None;
                self.register_row = if end { self.register_last_row } else { 0 };
            }
            View::Memory => {
                // Of the part that is in sight: the stack, or the data.
                let (first, after) = if self.mem_addr >= sim_engine::STACK_LIMIT.into() {
                    (STACK_VIEW, 0x8000_0000)
                } else {
                    (DATA_BASE, DATA_BASE + u64::from(sim_engine::DATA_SIZE))
                };
                self.mem_follow = false;
                self.mem_addr = if end { after - u64::from(self.rect_view.height.max(1)) * 4 } else { first };
            }
            // The log is counted from its end, and the renderer keeps it inside.
            View::Log => self.log_scroll = if end { 0 } else { usize::MAX },
            View::Code(_) | View::Output => self.code_scroll = Some(if end { self.code_rows.1 } else { 0 }),
        }
    }

    fn scroll_at(&mut self, rows: isize, x: u16, y: u16) {
        let pos = Position { x, y };
        if self.rect_view.contains(pos) {
            self.scroll_view(rows);
        } else if self.rect_source.contains(pos) {
            self.src_scroll = Some(self.src_scroll.unwrap_or(self.source_view.0).saturating_add_signed(rows));
        }
    }

    fn trigger(&mut self, act: Act) {
        match act {
            Act::Step => {
                self.stop_running();
                if self.halted() {
                    self.restart();
                } else if self.steps_by_line() {
                    self.next_line();
                } else {
                    self.step(1);
                }
            }
            Act::Cycle => {
                self.stop_running();
                self.step(1);
            }
            Act::Back => {
                if self.can_step_back() {
                    self.step_back();
                }
            }
            Act::RunPause => self.toggle_run(),
            Act::Show(view) => self.show(view),
            Act::NextView => self.turn_view(false),
            Act::Edit => self.write(None),
            Act::StopWriting => self.stop_writing(),
            Act::Save => self.save(),
            Act::Browse => {
                self.clear_input();
                self.type_char('/');
            }
            Act::Submit => {
                if self.naming {
                    self.take_name();
                } else if self.suggestions().is_empty() {
                    self.submit();
                } else {
                    self.complete(self.command_sel, true);
                }
            }
            Act::Cancel => {
                if self.asked.is_some() {
                    self.leaving = None;
                    self.close_popup();
                } else if self.naming {
                    self.naming = false;
                    self.leaving = None;
                    self.notice = None;
                    self.clear_input();
                } else if self.command_input.is_empty() {
                    self.dismiss_welcome();
                } else {
                    self.notice = None;
                    self.clear_input();
                }
            }
            Act::Command(idx) => self.complete(idx, true),
            Act::Choice(at) => self.choose(at),
            Act::Opens(lang) => self.example_lang = Some(lang),
            Act::Help => self.help_open = !self.help_open,
            Act::Key(code) => self.on_key(KeyEvent::new(code, KeyModifiers::NONE)),
        }
    }
}

/// About a translation that is right and that riscvsim cannot run.
fn copy_only(to: Lang, from: Lang, what: &str) -> String {
    let (to, from) = (to.name(), from.name());
    format!("This {to} does what your {from} does. It is for reading and copying, because riscvsim cannot run {what} in {to} yet.")
}

/// What the right side shows first.
fn home_view(lang: Lang) -> View {
    if lang.compiled() { View::Code(Lang::Asm) } else { View::Registers }
}

/// Where Memory starts. Compiled programs keep their variables on the stack.
fn first_address(lang: Lang) -> u64 {
    if lang.compiled() { STACK_VIEW } else { DATA_BASE }
}

/// The line of the program for line `asm` of what runs.
fn source_line(lang: Lang, built: &Built, asm: usize) -> Option<usize> {
    if lang.compiled() { built.lines.get(asm.checked_sub(1)?).copied().flatten() } else { Some(asm) }
}

/// The program files in `folder`, by name.
fn programs_in(folder: &str) -> Vec<String> {
    let program = |name: &String| !name.starts_with('.') && Lang::of_file(name).is_some();
    let mut names: Vec<String> = std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| entry.path().is_file())
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(program)
        .collect();
    names.sort();
    names
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    fn app(tour: bool) -> App {
        App::new(
            None,
            "addi x5, x0, 1\n".into(),
            "sample.s".into(),
            tour,
            Arc::new(Mutex::new(None)),
            crate::doctor::InstallMethod::Manual,
        )
    }

    /// `--tour` opens the same start screen a plain launch does.
    #[test]
    fn a_launch_without_a_file_opens_the_start_screen() {
        for tour in [false, true] {
            let mut app = app(tour);
            app.boot();
            assert_eq!(app.gate, Gate::Welcome);
            app.on_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
            assert_eq!(app.gate, Gate::Done);
            assert_eq!(app.snap.as_ref().unwrap().cycle, 0, "Enter opens the program and runs nothing");
        }
    }

    #[test]
    fn files_open_ready_unless_the_tour_is_requested() {
        for tour in [false, true] {
            let mut app = App::new(
                Some(PathBuf::from("examples/prog.s")),
                "addi x5, x0, 1\n".into(),
                "prog.s".into(),
                tour,
                Arc::new(Mutex::new(None)),
                crate::doctor::InstallMethod::Manual,
            );
            app.boot();
            assert!(app.assembled());
            assert_eq!(app.gate == Gate::Welcome, tour);
            assert!(app.command_input.is_empty());
        }
    }

    #[test]
    fn slash_serve_hands_over_rv32_and_rv64_programs() {
        for (source, xlen) in [("addi x5, x0, 1\n", 32u32), ("addi x5, x0, 1\naddw x6, x5, x5\n", 64)] {
            let mut app = app(false);
            app.source = source.into();
            app.xlen = xlen;
            app.boot();
            app.execute_command("/serve --port 8080");
            let request = app.serve_request.as_ref().expect("a serve request, not a refusal");
            assert_eq!((request.xlen, request.port), (xlen, Some(8080)));
            assert_eq!(request.source, source);
            assert!(app.quit);
            assert!(!app.log.iter().any(|l| l.kind == "error"), "no error logged");
        }
    }
}
