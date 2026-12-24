//! All TUI rendering. State lives in `App`; this module turns it into a
//! frame and records the clickable hit regions for the mouse handler.
//!
//! The screen, top to bottom: the logo with the program's name and
//! progress, panels for the program and a view, a panel for the pipeline,
//! one sentence about the cycle, the input line between two rules, and the
//! keys that work now. Popups sit at the bottom, over the pipeline and the
//! input; the panels above shrink to make room, so none is ever cut off.

use super::app::{Act, App, Gate, Hit, Intro, Popup, Side, View, INTRO_THEMES};
use super::code::Lang;
use super::commands::{COMMANDS, MORE};
use super::logo::{self, Fill};
use super::samples::{EXAMPLES, PROCESSOR_EXAMPLES};
use super::theme::{self, Th, Tone, GREEN, LINE, ROW, SOFT};
use crate::explain::{self, Kind};
use crate::machine::{self, StageState};
use crate::term::{char_width, text_width, wrap, wrap_at_most};
use ratatui::crossterm::event::KeyCode;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Clear, Paragraph, Wrap};
use ratatui::Frame;

const STAGES: [(&str, &str); 5] =
    [("IF", "Fetch"), ("ID", "Decode"), ("EX", "Execute"), ("MEM", "Memory"), ("WB", "Write back")];

/// What each stage does, for the start screen.
const STAGE_WORK: [&str; 5] = [
    "get the next instruction",
    "read what it asks for",
    "do the math",
    "load or store a value",
    "save the result",
];

/// The narrowest and shortest windows the screen is drawn in.
const MIN_WIDTH: u16 = 60;
const MIN_HEIGHT: u16 = 20;
/// From this width the program and the view sit side by side.
const SIDE_BY_SIDE: u16 = 80;
/// From this height panels have an empty row under their title.
const ROOMY: u16 = 28;
/// Below this height the pipeline has no border.
const SHORT: u16 = 24;
/// Rows for the rule, the input, the second rule and the keys.
const INPUT_ROWS: u16 = 4;
/// The most choices a popup shows at once.
const MOST_CHOICES: u16 = 10;

fn bold() -> Style {
    Style::new().add_modifier(Modifier::BOLD)
}

fn italic() -> Style {
    Style::new().add_modifier(Modifier::ITALIC)
}

/// `s` in at most `w` columns, cut between words. Only a first word wider
/// than the room is cut itself.
fn fit(s: &str, w: usize, unicode: bool) -> String {
    if text_width(s) <= w {
        return s.to_string();
    }
    let ellipsis = if unicode { "…" } else { "~" };
    let room = w.saturating_sub(1);
    let mut used = 0;
    let mut end = 0;
    let mut word_end = 0;
    let mut before = ' ';
    for (i, c) in s.char_indices() {
        if c == ' ' && before != ' ' {
            word_end = i;
        }
        if used + char_width(c) > room {
            break;
        }
        used += char_width(c);
        end = i + c.len_utf8();
        before = c;
    }
    let cut = if s[..word_end].trim().is_empty() { end } else { word_end };
    format!("{}{ellipsis}", &s[..cut])
}

/// Keep the editing end visible, even for a long path or a wide character.
fn input_tail(text: &str, width: usize) -> &str {
    let mut used = 0;
    for (i, ch) in text.char_indices().rev() {
        used += char_width(ch);
        if used > width {
            return &text[i + ch.len_utf8()..];
        }
    }
    text
}

fn put(f: &mut Frame, x: u16, y: u16, w: u16, line: impl Into<Line<'static>>) {
    let area = Rect::new(x, y, w, 1).intersection(f.area());
    f.render_widget(Paragraph::new(line.into()), area);
}

/// Color a row from edge to edge, keeping the text on it.
fn fill(f: &mut Frame, x: u16, y: u16, w: u16, style: Style) {
    let area = Rect::new(x, y, w, 1).intersection(f.area());
    f.buffer_mut().set_style(area, style);
}

/// A rounded border around `area`, with a title in its top edge.
fn panel(f: &mut Frame, th: &Th, area: Rect, tone: Tone, title: Option<Span<'static>>) {
    let style = th.fg(tone);
    let across = th.sym("─", "-").repeat(area.width as usize - 2);
    let edge = |left: &str, right: &str| Span::styled(format!("{left}{across}{right}"), style);
    put(f, area.x, area.y, area.width, edge(th.sym("╭", "+"), th.sym("╮", "+")));
    put(f, area.x, area.bottom() - 1, area.width, edge(th.sym("╰", "+"), th.sym("╯", "+")));
    for y in area.y + 1..area.bottom() - 1 {
        put(f, area.x, y, 1, Span::styled(th.sym("│", "|"), style));
        put(f, area.right() - 1, y, 1, Span::styled(th.sym("│", "|"), style));
    }
    if let Some(title) = title {
        let w = text_width(&title.content) as u16;
        put(f, area.x + 2, area.y, w, title);
    }
}

/// The rows inside a panel, below the empty one that roomy windows have.
fn inside(area: Rect, roomy: bool) -> Rect {
    let gap = u16::from(roomy && area.height > 4);
    Rect::new(area.x + 1, area.y + 1 + gap, area.width - 2, area.height - 2 - gap)
}

fn title(th: &Th, text: &str) -> Span<'static> {
    Span::styled(format!(" {text} "), th.strong())
}

/// The title of the side `side`. It is bold, except while the other side has
/// the keyboard. Without color a mark shows which one does.
fn side_title(th: &Th, text: &str, style: Style, side: Side, keyboard: Side) -> Span<'static> {
    let mark = if side == keyboard && !th.color { "> " } else { "" };
    let style = if side == keyboard || keyboard == Side::Stepping { style } else { style.remove_modifier(Modifier::BOLD) };
    Span::styled(format!(" {mark}{text} "), style)
}

pub fn draw(f: &mut Frame, app: &mut App) {
    draw_frame(f, app);
    let th = Th { color: app.caps.color, unicode: app.caps.unicode, depth: app.depth, light: app.light() };
    readable_rows(f, &th);
    if !app.caps.unicode {
        ascii_fallback(f);
    }
}

/// Text in the terminal's own color gets one that can be read where the row
/// behind it is filled.
fn readable_rows(f: &mut Frame, th: &Th) {
    if !th.color {
        return;
    }
    let filled = [ROW, theme::YELLOW_ROW, theme::RED_ROW, theme::LABEL].map(|tone| th.color(tone));
    let text = th.color(theme::ON_ROW);
    for cell in &mut f.buffer_mut().content {
        if cell.fg == ratatui::style::Color::Reset && filled.contains(&cell.bg) {
            cell.fg = text;
        }
    }
}

/// Terminals without Unicode: the layout already uses ASCII symbols, so
/// this only catches what a program or a path brings with it.
fn ascii_fallback(f: &mut Frame) {
    let area = f.area();
    let buf = f.buffer_mut();
    for y in area.top()..area.bottom() {
        for x in area.left()..area.right() {
            let cell = &mut buf[(x, y)];
            if !cell.symbol().is_ascii() {
                cell.set_symbol("?");
            }
        }
    }
}

fn draw_frame(f: &mut Frame, app: &mut App) {
    app.hits.clear();
    app.rect_source = Rect::default();
    app.rect_view = Rect::default();
    let th = Th { color: app.caps.color, unicode: app.caps.unicode, depth: app.depth, light: app.light() };
    let area = f.area();

    if area.width < MIN_WIDTH || area.height < MIN_HEIGHT {
        let msg = Paragraph::new(vec![
            Line::from(""),
            Line::from(Span::styled("riscvsim needs a bigger window", bold())),
            Line::from(format!("now {}x{}, needs at least {MIN_WIDTH}x{MIN_HEIGHT}", area.width, area.height)),
            Line::from(""),
            Line::from("make the window larger, or press Ctrl+C to quit"),
        ])
        .wrap(Wrap { trim: true })
        .centered();
        f.render_widget(msg, area);
        return;
    }

    if let Some(intro) = app.intro {
        draw_intro(f, app, &th, intro);
        draw_footer(f, app, &th, area.height - 1);
        return;
    }

    let input = area.height - INPUT_ROWS;
    let popup = app.popup();
    let commands = !app.help_open && popup.is_none() && !app.suggestions().is_empty();
    // Popups end above the keys, everything else above the input.
    let end = area.height - if area.height >= SHORT { 2 } else { 1 };
    let top = if app.help_open {
        draw_keys(f, app, &th, end)
    } else if let Some(popup) = popup {
        draw_popup(f, app, &th, popup, end)
    } else if commands {
        draw_commands(f, app, &th, input)
    } else {
        input
    };
    if app.gate == Gate::Welcome {
        draw_start(f, app, &th, top);
    } else {
        draw_program_screen(f, app, &th, top, app.help_open || popup.is_some() || commands);
    }
    if !app.help_open && popup.is_none() {
        draw_input(f, app, &th, input);
    }
    draw_footer(f, app, &th, area.height - 1);
}

// ---------------------------------------------------------------------------
// Logo and the lines beside it
// ---------------------------------------------------------------------------

fn draw_logo(f: &mut Frame, th: &Th, fills: [Fill; 4]) {
    draw_logo_at(f, th, fills, 0, 1);
}

/// The logo from column `left`, `size` times as wide and as high.
fn draw_logo_at(f: &mut Frame, th: &Th, fills: [Fill; 4], left: u16, size: u16) {
    for y in 0..logo::ROWS * size {
        let (x, w) = logo::bar(y / size);
        let (x, w) = (left + x * size, w * size);
        if !(th.color && th.unicode) {
            put(f, x, y, w, "#".repeat(w as usize));
            continue;
        }
        let tone = match fills[usize::from(y / size)] {
            Fill::Level(level) => theme::LOGO[level],
            Fill::Yellow => theme::YELLOW,
        };
        fill(f, x, y, w, th.bg(tone));
    }
}

/// The logo's colors on the first screens: one pass after the launch.
fn first_fills(app: &App) -> [Fill; 4] {
    if app.prefs.motion {
        logo::launch(app.clock.now().duration_since(app.launched))
    } else {
        logo::fills(0, false, false)
    }
}

/// The rows inside the panel of a first-time page. Both pages have the same,
/// so that nothing jumps between them.
const INTRO_ROWS: u16 = 11;

/// The first-time pages: the colors, then the keys.
fn draw_intro(f: &mut Frame, app: &mut App, th: &Th, intro: Intro) {
    let Rect { width, height, .. } = f.area();
    let big = width >= SIDE_BY_SIDE && height >= SHORT;
    // The big logo ends at column 16, and the text has one row above it.
    let (x, y, end) = if big { (19, 2, 2 * logo::ROWS) } else { (logo::TEXT_COLUMN, 0, logo::ROWS) };
    draw_logo_at(f, th, first_fills(app), if big { 2 } else { 0 }, if big { 2 } else { 1 });
    let room = width - x;
    put(f, x, y, room, Line::from(vec![Span::raw("Welcome to "), Span::styled("riscvsim", th.strong())]));
    let about = if intro.page == 1 {
        "Write code and watch a processor run it, one step at a time."
    } else {
        "Four keys are all you need."
    };
    for (i, line) in wrap(about, room as usize - 1).into_iter().enumerate() {
        put(f, x, y + 1 + i as u16, room, line);
    }

    let area = Rect::new(1, end + 1, width - 1, INTRO_ROWS + 2);
    let name = if intro.page == 1 { "Which colors look right?" } else { "The keys" };
    panel(f, th, area, LINE, Some(title(th, name)));
    let mut y = area.y + 2;
    if intro.page == 1 {
        for (at, (_, name)) in INTRO_THEMES.iter().enumerate() {
            draw_choice(f, app, th, area, y, Choice { name, what: "", column: 0, act: Act::Choice(at), selected: at == intro.sel });
            y += 1;
        }
        draw_preview(f, th, area, y + 1);
        return;
    }
    let keys = [
        ("Enter", "run the next line"),
        ("Shift+Tab", "move between your code and the result"),
        ("Tab", "change what the result shows"),
        ("/", "see everything riscvsim can do"),
    ];
    for (key, what) in keys {
        put(f, area.x + 3, y, area.width - 4, Line::from(vec![Span::styled(format!("{key:<12}"), th.strong()), Span::raw(what)]));
        y += 1;
    }
    y += 1;
    for text in ["The bottom line always shows the keys that work right now.", "Type /welcome to see this again."] {
        for line in wrap(text, area.width as usize - 5) {
            put(f, area.x + 3, y, area.width - 4, line);
            y += 1;
        }
    }
}

/// A small program with its second line running, in the colors of the app.
fn draw_preview(f: &mut Frame, th: &Th, area: Rect, y: u16) {
    for (i, code) in ["int a = 5;", "int b = a + 7;"].into_iter().enumerate() {
        let (y, here) = (y + i as u16, i == 1);
        let (mark, style) = if here { (th.sym("❯", ">"), th.fg(GREEN).add_modifier(Modifier::BOLD)) } else { (" ", th.fg(SOFT)) };
        let mut line = vec![Span::styled(format!("{mark} {}  ", i + 1), style)];
        line.extend(line_spans(code, Lang::C, th));
        put(f, area.x + 3, y, area.width - 4, Line::from(line));
        if here {
            fill(f, area.x + 1, y, area.width - 2, th.bg(ROW));
        }
    }
    for (i, (name, value)) in [("t0", "5"), ("t1", "12")].into_iter().enumerate() {
        let (y, now) = (y + 3 + i as u16, i == 1);
        let style = if now { th.fg(GREEN).add_modifier(Modifier::BOLD) } else { Style::new() };
        put(f, area.x + 5, y, area.width - 6, Line::from(vec![Span::styled(format!("{name:<5}"), th.fg(theme::REGISTERS)), Span::styled(value, style)]));
        if now {
            fill(f, area.x + 1, y, area.width - 2, th.bg(ROW));
        }
    }
}

/// The start screen: what riscvsim is, above the first question.
fn draw_start(f: &mut Frame, app: &App, th: &Th, limit: u16) {
    let Rect { width, height, .. } = f.area();
    draw_logo(f, th, first_fills(app));
    let x = logo::TEXT_COLUMN;
    let room = width - x - 1;
    put(f, x, 0, room, Span::styled("riscvsim", th.strong()));
    put(f, x, 1, room, "Watch a processor run your code");
    let update = app.update_status.lock().ok().and_then(|s| s.clone()).filter(|s| s.update_available);
    let mut version = vec![Span::styled(format!("version {}", env!("CARGO_PKG_VERSION")), th.fg(SOFT))];
    if let Some(update) = update {
        version.push(Span::styled(format!(", {} is out: ", update.latest), th.fg(SOFT)));
        version.push(Span::styled("/doctor", th.strong()));
    }
    put(f, x, 2, room, Line::from(version));

    // Beside the logo's last row, and below it when the window is narrow.
    let hidden = app.newer_copy.lock().ok().and_then(|slot| slot.clone()).map_or_else(Vec::new, |newer| {
        wrap(&format!("A newer riscvsim ({newer}) is installed, but this one opens first. /doctor shows how to fix it."), room as usize)
    });
    for (i, line) in hidden.iter().enumerate() {
        put(f, x, 3 + i as u16, room, line.clone());
    }

    let top = if height >= SHORT { 5 } else { 4 };
    let top = if hidden.is_empty() { top } else { top.max(4 + hidden.len() as u16) };
    let steps = STAGES.len() as u16;
    let room = limit.saturating_sub(top);
    let mut about = wrap("Every instruction goes through these five steps. riscvsim shows you each one.", width as usize - 6);
    if room < steps + about.len() as u16 + 2 {
        about = vec!["Every instruction goes through these five steps.".into()];
    }
    let bare = steps + about.len() as u16 + 2;
    // The languages of a new program have the screen to themselves.
    if room < bare || app.popup() == Some(Popup::New) {
        return;
    }
    let gap = u16::from(room >= bare + 3);
    let area = Rect::new(1, top, width - 2, bare + 3 * gap);
    panel(f, th, area, LINE, Some(title(th, "How it works")));
    for (i, ((stage, name), work)) in STAGES.iter().zip(STAGE_WORK).enumerate() {
        let at = i as u16;
        let line = vec![Span::styled(format!(" {name:<10} "), if *stage == "EX" { th.label(GREEN) } else { th.tab() }), Span::raw(format!("  {work}"))];
        put(f, area.x + 3 + 3 * at, top + 1 + gap + at, area.width - 4 - 3 * at, Line::from(line));
    }
    for (i, line) in about.into_iter().enumerate() {
        put(f, area.x + 3, top + 1 + 2 * gap + steps + i as u16, area.width - 4, Span::styled(line, th.fg(SOFT)));
    }
}

/// The program's name and progress. Returns the first row below.
fn draw_header(f: &mut Frame, app: &App, th: &Th) -> u16 {
    let Rect { width, height, .. } = f.area();
    let snap = app.snap.as_ref();
    let cycle = snap.map_or(0, |s| s.cycle);
    let current = app.current_line();
    let waiting = app.current_asm().is_some_and(|(_, w)| w);
    let done = !app.writing && snap.is_some_and(|s| s.halt.as_ref().is_some_and(|h| h.kind == "complete"));
    let side = width >= SIDE_BY_SIDE;

    let progress = if width >= 90 { 24 } else { 20 };
    let started = cycle > 0;
    let count = match app.trial.total {
        Some(total) => format!("cycle {cycle} of {total}"),
        None => format!("cycle {cycle}"),
    };
    let mut state = Vec::new();
    let refused = app.refused.as_ref().and_then(|refused| refused.why.line);
    if app.writing {
        state.push(Span::styled("Writing", th.fg(GREEN)));
    } else if let Some(line) = refused {
        state.push(Span::raw(format!("line {line}")));
    } else if let Some((line, _)) = app.errors.first() {
        let what = if app.unsupported { "is not supported" } else { "has an error" };
        let at = if *line > 0 { format!("line {line} {what}") } else { format!("this program {what}") };
        state.push(Span::styled(at, th.fg(theme::RED)));
    } else if done {
        let done = if side { "Done".to_string() } else { format!("Done in {cycle} cycles") };
        state.push(Span::styled(done, th.fg(GREEN)));
    } else if app.halted() {
        state.push(Span::styled(format!("stopped at cycle {cycle}"), th.fg(theme::RED)));
    } else if !started {
        state.push(Span::raw("ready"));
    } else {
        let line = current.map(|(line, _)| format!("line {line}"));
        let parts: Vec<String> = (!side).then(|| count.clone()).into_iter().chain(line).collect();
        state.push(Span::raw(parts.join(", ")));
        if waiting {
            state.push(Span::raw(if state.iter().all(|s| s.content.is_empty()) { "" } else { ", " }));
            state.push(Span::styled("waiting", th.fg(theme::YELLOW)));
        }
    }
    let name_style = th.strong();
    if !side && height < ROOMY {
        // One row, so that the stacked panels keep theirs.
        let used: usize = state.iter().map(|s| text_width(&s.content)).sum();
        let name = fit(&app.file_name, (width as usize).saturating_sub(used + 5), th.unicode);
        let mut line = vec![Span::styled(name, name_style), Span::raw("   ")];
        line.extend(state);
        put(f, 1, 0, width - 2, Line::from(line));
        return 1;
    }
    draw_logo(f, th, logo::fills(if app.prefs.motion && !app.writing { cycle } else { 0 }, waiting, done));
    let x = logo::TEXT_COLUMN;
    let room = width - x - if side { progress + 4 } else { 1 };
    put(f, x, 0, room, Span::styled(fit(&app.file_name, room as usize, th.unicode), name_style));
    let language = match (app.lang, app.xlen) {
        (Lang::Asm, 64) => "RISC-V 64-bit".to_string(),
        (lang, 64) if app.assembled() || app.writing => format!("{} on 64-bit RISC-V", lang.name()),
        (lang, _) => lang.name().to_string(),
    };
    let n = app.listing.len();
    let size = if n == 1 { "1 instruction".to_string() } else { format!("{n} instructions") };
    let what = if app.assembled() || (app.writing && n > 0) { format!("{language}, {size}") } else { language };
    put(f, x, 1, room, Span::styled(what, th.fg(SOFT)));
    put(f, x, 2, width - x - 1, Line::from(state));
    if side && app.assembled() && started && !app.writing && app.refused.is_none() {
        let w = text_width(&count) as u16;
        put(f, width - 2 - w, 0, w, Span::styled(count, bold()));
        if let Some(total) = app.trial.total {
            let past = (cycle.min(total) * u64::from(progress)).div_ceil(total.max(1)) as usize;
            let rest = if th.color { th.sym("━", "-") } else { th.sym("─", "-") };
            put(
                f,
                width - 2 - progress,
                1,
                progress,
                Line::from(vec![
                    Span::styled(th.sym("━", "=").repeat(past), th.fg(GREEN)),
                    Span::styled(rest.repeat(progress as usize - past), th.fg(LINE)),
                ]),
            );
        }
    }
    if height >= SHORT { logo::ROWS + 1 } else { logo::ROWS }
}

// ---------------------------------------------------------------------------
// The program screen
// ---------------------------------------------------------------------------

/// Everything between the top and `limit`. Under a popup (`covered`) only
/// the program and the view are left.
fn draw_program_screen(f: &mut Frame, app: &mut App, th: &Th, limit: u16, covered: bool) {
    let Rect { width, height, .. } = f.area();
    let side = width >= SIDE_BY_SIDE;
    let roomy = height >= ROOMY;
    if covered && limit < logo::ROWS {
        // Only the name fits above a page this long.
        let room = width - logo::TEXT_COLUMN - 1;
        let name = fit(&app.file_name, room as usize, th.unicode);
        put(f, logo::TEXT_COLUMN, 0, room, Span::styled(name, th.strong()));
        return;
    }
    let top = draw_header(f, app, th);
    if covered {
        draw_body(f, app, th, top, limit);
        return;
    }

    let (kind, text) = match &app.notice {
        Some((text, tone)) => (if *tone == "err" { Kind::Error } else { Kind::Plain }, text.clone()),
        None => app.sentence(),
    };
    let said = wrap_at_most(&text, width as usize - 5, 4, th.unicode);
    let border = height >= SHORT;
    // Reading a translation, or a program that does not run, there is no
    // instruction in any stage yet.
    let idle = app.writing || app.at_rest().is_some() || !app.assembled();
    let strip = match (idle, side) {
        (true, _) => 0,
        (_, true) => 2 + 2 * u16::from(border),
        _ => 5 + 2 * u16::from(border),
    };
    // An empty row on each side of the sentence, when there is room.
    let variables = u16::from(app.steps_by_line() && app.assembled() && !app.writing);
    // The result has a panel of its own, so its length does not count.
    let lines = variables + if kind == Kind::Done { 1 } else { said.len() as u16 };
    let around = if roomy { 2 } else { u16::from(side) };
    let talk = lines.max(2) + around;
    let below = limit - talk - strip;
    if kind == Kind::Done {
        // As tall as it has to be. Printed lines give way first: the count
        // of the rest stays, and so does everything below it.
        let room = width as usize - 6;
        let most = limit.saturating_sub(top + SMALLEST_BODY);
        let mut rows = result_lines(app, th, room, &text, PRINTED_ROWS);
        for shown in (0..PRINTED_ROWS).rev() {
            if rows.len() as u16 + 2 > most {
                rows = result_lines(app, th, room, &text, shown);
            }
        }
        let need = rows.len() as u16 + 2;
        let gap = u16::from(roomy && need < limit - below);
        let below = below.min(limit.saturating_sub(need + gap));
        draw_body(f, app, th, top, below);
        draw_result(f, th, Rect::new(1, below, width - 2, limit - below), rows);
        return;
    }
    draw_body(f, app, th, top, below);
    let area = Rect::new(1, below, width - 2, strip);
    if border && !idle {
        panel(f, th, area, LINE, Some(title(th, "Pipeline")));
    }
    let y = area.y + u16::from(border);
    if idle {
        // The sentence says it all.
    } else if side {
        draw_strip(f, app, th, y);
    } else {
        draw_stage_rows(f, app, th, y);
    }
    let first = below + strip + if lines < talk { 1.min(around) } else { 0 };
    let tone = match kind {
        Kind::Error => theme::RED,
        Kind::Stall => theme::YELLOW,
        _ => GREEN,
    };
    for (i, line) in said.into_iter().enumerate() {
        let y = first + i as u16;
        if th.color {
            fill(f, 2, y, 1, th.bg(tone));
        } else {
            put(f, 2, y, 1, th.sym("▌", "|"));
        }
        let style = if kind == Kind::Error { th.fg(tone).patch(italic()) } else { italic() };
        put(f, 4, y, width - 5, Span::styled(line, style));
    }
    if variables > 0 {
        draw_variables(f, app, th, first + lines - 1);
    }
}

/// The running function's variables, as many as fit.
fn draw_variables(f: &mut Frame, app: &App, th: &Th, y: u16) {
    let mut room = f.area().width as usize - 5;
    let mut spans = Vec::new();
    for (name, value) in &app.variables {
        let value = value.to_string();
        let gap = if spans.is_empty() { "" } else { "     " };
        let need = gap.len() + text_width(name) + 1 + value.len();
        if need > room {
            break;
        }
        room -= need;
        spans.push(Span::raw(gap));
        spans.push(Span::styled(format!("{name} "), th.fg(theme::REGISTERS)));
        spans.push(Span::styled(value, bold()));
    }
    put(f, 4, y, f.area().width - 5, Line::from(spans));
}

/// The program and the view, side by side or stacked, from `top` to `end`.
fn draw_body(f: &mut Frame, app: &mut App, th: &Th, top: u16, end: u16) {
    let width = f.area().width;
    let rows = end.saturating_sub(top);
    if rows < 3 {
        return;
    }
    if width >= SIDE_BY_SIDE {
        let left = width / 2;
        draw_source(f, app, th, Rect::new(1, top, left, rows));
        draw_view(f, app, th, Rect::new(left + 2, top, width - left - 3, rows));
        return;
    }
    if rows < 6 && app.on_result() {
        // There is room for one side, and the keyboard is on this one.
        draw_view(f, app, th, Rect::new(1, top, width - 2, rows));
        return;
    }
    let lines = app.source.lines().count() as u16;
    let program = if rows < 6 { rows } else { (lines + 2).min(rows.div_ceil(2)).max(rows.saturating_sub(18)).max(3) };
    draw_source(f, app, th, Rect::new(1, top, width - 2, program));
    if program < rows {
        draw_view(f, app, th, Rect::new(1, top + program, width - 2, rows - program));
    }
}

/// Words that C, C++ and Rust keep for themselves.
const KEYWORDS: &[&str] = &[
    "auto", "bool", "break", "char", "const", "continue", "do", "else", "false", "fn", "for", "i32", "if", "in", "int", "let",
    "long", "loop", "mut", "return", "struct", "true", "unsigned", "void", "while",
];

/// Where the code on a line ends and its comment begins.
fn code_end(line: &str, lang: Lang) -> usize {
    if lang == Lang::Asm {
        return explain::code_part(line).len();
    }
    [line.find("//"), line.find("/*")].into_iter().flatten().min().unwrap_or(line.len())
}

/// A line of a program in color.
fn line_spans(line: &str, lang: Lang, th: &Th) -> Vec<Span<'static>> {
    let (code, comment) = line.split_at(code_end(line, lang));
    let mut spans = if lang == Lang::Asm { code_spans(code, th) } else { source_spans(code, th) };
    spans.push(Span::styled(comment.to_string(), th.fg(theme::COMMENTS).patch(italic())));
    spans
}

/// C, C++ or Rust: bold keywords, and numbers.
fn source_spans(code: &str, th: &Th) -> Vec<Span<'static>> {
    let wordy = |c: char| c.is_alphanumeric() || c == '_';
    let mut spans = Vec::new();
    let mut rest = code;
    while let Some(first) = rest.chars().next() {
        let kind = wordy(first);
        let end = rest.char_indices().find(|(_, c)| wordy(*c) != kind).map_or(rest.len(), |(i, _)| i);
        let (word, after) = rest.split_at(end);
        let style = if first.is_ascii_digit() {
            th.fg(theme::NUMBERS)
        } else if KEYWORDS.contains(&word) {
            bold()
        } else {
            Style::new()
        };
        spans.push(Span::styled(word.to_string(), style));
        rest = after;
    }
    spans
}

/// RISC-V in color: bold instruction names, registers and numbers.
fn code_spans(code: &str, th: &Th) -> Vec<Span<'static>> {
    let mut spans = Vec::new();
    let mut named = false;
    let mut rest = code;
    while let Some(first) = rest.chars().next() {
        let wordy = |c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '.');
        let text = first == '"';
        let end = if text {
            rest[1..].find('"').map_or(rest.len(), |i| i + 2)
        } else if wordy(first) || first == '-' {
            rest.char_indices().skip(1).find(|(_, c)| !wordy(*c)).map_or(rest.len(), |(i, _)| i)
        } else {
            rest.char_indices().find(|(_, c)| wordy(*c) || matches!(c, '-' | '"')).map_or(rest.len(), |(i, _)| i)
        };
        let (word, after) = rest.split_at(end);
        let style = if text || !word.contains(wordy) {
            Style::new()
        } else if word.trim_start_matches('-').starts_with(|c: char| c.is_ascii_digit()) {
            th.fg(theme::NUMBERS)
        } else if named && explain::reg_index(word).is_some() {
            th.fg(theme::REGISTERS)
        } else if !named && !after.trim_start().starts_with(':') {
            // The first word that is not a label or a directive.
            named = true;
            if word.starts_with('.') { Style::new() } else { bold() }
        } else {
            Style::new()
        };
        spans.push(Span::styled(word.to_string(), style));
        rest = after;
    }
    spans
}

fn draw_source(f: &mut Frame, app: &mut App, th: &Th, area: Rect) {
    let name = if app.lang == Lang::Asm && app.xlen == 64 { "RISC-V 64-bit" } else { app.lang.name() };
    let typing = app.typing();
    let name = side_title(th, name, th.strong(), Side::Code, app.keyboard());
    panel(f, th, area, if typing { SOFT } else { LINE }, Some(name));
    if typing {
        let label = " editing ";
        let w = label.len() as u16;
        put(f, area.right() - 2 - w, area.y, w, Span::styled(label, th.fg(SOFT)));
    }
    let area = inside(area, f.area().height >= ROOMY);
    app.rect_source = area;
    app.hits.push(Hit { rect: area, act: Act::Edit });
    let lines: Vec<String> = if app.writing { app.editor.lines().to_vec() } else { app.source.lines().map(String::from).collect() };
    let cursor = app.writing.then(|| app.editor.cursor());
    let rows = area.height as usize;
    let digits = lines.len().to_string().len().max(2);
    let current = app.current_line();
    let refused = app.refused.as_ref().and_then(|refused| refused.why.line);
    let bad = |n: usize| refused == Some(n) || app.errors.iter().any(|(line, _)| *line == n);
    let room = (area.width as usize).saturating_sub(digits + 6);
    let flat = |text: &str| text.replace('\t', "    ");
    // Only the line that runs now takes more rows than one.
    let pieces = match (current, app.writing) {
        (Some((line, _)), false) => lines.get(line - 1).map_or(Vec::new(), |text| pieces(&flat(text), room, WRAPPED_ROWS)),
        _ => Vec::new(),
    };
    let extra = pieces.len().saturating_sub(1);
    let last_top = (lines.len() + extra).saturating_sub(rows);
    let error = app.errors.first().map(|(line, _)| *line);
    let halted = app.halted();
    let point = cursor.map(|(line, _)| line).or(refused).or(current.map(|(line, _)| line)).or(error);
    let top = match (app.src_scroll, point) {
        (Some(manual), _) => manual.min(last_top),
        // Keep the current line in sight, with what comes next below it.
        (None, Some(line)) => line.saturating_sub(1 + rows / 2).min(last_top),
        (None, None) if halted => last_top,
        // Nothing has started: begin with the first instruction in sight.
        (None, None) => {
            let begin = app.pipeline.as_ref().filter(|_| app.lang == Lang::Asm).and_then(|p| p.line_at(app.snap.as_ref()?.pc));
            begin.map_or(0, |line| line.saturating_sub(1 + rows / 2)).min(last_top)
        }
    };
    // All rows of the current line are in sight.
    let top = match (app.src_scroll, current) {
        (None, Some((line, _))) => top.max((line + extra).saturating_sub(rows)).min(line - 1),
        _ => top,
    };
    if app.src_scroll.is_some() {
        app.src_scroll = Some(top);
    }
    // A long line slides left to keep the cursor in sight.
    let along = cursor.map_or(0, |(line, col)| text_width(&flat(&lines[line - 1].chars().take(col).collect::<String>())));
    let slide = (along + 1).saturating_sub(room);
    app.source_view = (top, slide, area.x + digits as u16 + 5);
    app.source_rows.clear();
    for (at, text) in lines.iter().enumerate().skip(top) {
        let n = at + 1;
        let row = app.source_rows.len();
        if row >= rows {
            break;
        }
        let y = area.y + row as u16;
        let here = current.filter(|(line, _)| *line == n).or(cursor.filter(|(line, _)| *line == n).map(|(line, _)| (line, false)));
        let tones = match here {
            _ if bad(n) => Some((theme::RED, theme::RED_ROW)),
            Some((_, true)) => Some((theme::YELLOW, theme::YELLOW_ROW)),
            Some(_) => Some((GREEN, ROW)),
            None => None,
        };
        let (mark, style) = match tones {
            Some((tone, _)) => (th.sym("❯", ">"), th.fg(tone).add_modifier(Modifier::BOLD)),
            None => (" ", th.fg(SOFT)),
        };
        let pause = if app.breakpoints.contains(&n) { th.sym("●", "*") } else { " " };
        let text = flat(text);
        if extra > 0 && current.is_some_and(|(line, _)| line == n) {
            let spans = line_spans(&text, app.lang, th);
            let (tone, back) = tones.unwrap_or((GREEN, ROW));
            for (i, piece) in pieces.iter().enumerate().take(rows - row) {
                let (sign, stop, number) = if i == 0 { (mark, pause, format!("{n:>digits$}  ")) } else { (" ", " ", " ".repeat(digits + 2)) };
                let mut row = vec![Span::raw(" "), Span::styled(sign, style), Span::styled(stop, th.fg(theme::RED)), Span::styled(number, style)];
                row.push(Span::raw(" ".repeat(piece.indent)));
                row.extend(part_of(&spans, piece.from, piece.to));
                if piece.cut {
                    row.push(Span::raw(th.sym("…", "~")));
                }
                let y = y + i as u16;
                put(f, area.x, y, area.width, Line::from(row));
                fill(f, area.x, y, area.width, th.bg(back));
                if i > 0 && !th.color {
                    put(f, area.x + 1, y, 1, Span::styled(th.sym("│", "|"), th.fg(tone)));
                }
                app.source_rows.push((n, piece.from, piece.indent));
            }
            continue;
        }
        app.source_rows.push((n, slide, 0));
        let shown = if app.writing { text.chars().skip(slide).collect() } else { fit(&text, room, th.unicode) };
        let mut spans = vec![
            Span::raw(" "),
            Span::styled(mark, style),
            Span::styled(pause, th.fg(theme::RED)),
            Span::styled(format!("{n:>digits$}  "), style),
        ];
        spans.extend(line_spans(&shown, app.lang, th));
        put(f, area.x, y, area.width, Line::from(spans));
        if let Some((_, back)) = tones {
            fill(f, area.x, y, area.width, th.bg(back));
        }
        if typing && cursor.is_some_and(|(line, _)| line == n) {
            let x = app.source_view.2 + (along - slide) as u16;
            fill(f, x, y, 1, Style::new().add_modifier(Modifier::REVERSED));
        }
    }
}

/// The most rows the current line takes.
const WRAPPED_ROWS: usize = 3;

/// One row of a line that is too long for its panel: the letters `from` up
/// to `to`, after `indent` empty columns. `cut` when the line goes on.
struct Piece {
    from: usize,
    to: usize,
    indent: usize,
    cut: bool,
}

/// `text` in rows of at most `room` columns, broken between words where
/// that is possible. The rows after the first start below the text.
fn pieces(text: &str, room: usize, most: usize) -> Vec<Piece> {
    let letters: Vec<char> = text.trim_end().chars().collect();
    let lead = letters.iter().take_while(|c| **c == ' ').count();
    let mut out: Vec<Piece> = Vec::new();
    let mut from = 0;
    while from < letters.len() || out.is_empty() {
        let indent = if out.is_empty() { 0 } else { (lead + 2).min(room / 3) };
        let last = out.len() + 1 == most;
        let mut to = from;
        let mut used = indent;
        while to < letters.len() && used + char_width(letters[to]) <= room {
            used += char_width(letters[to]);
            to += 1;
        }
        let cut = last && to < letters.len();
        if cut {
            to = to.saturating_sub(1).max(from);
        } else if to < letters.len() && letters[to] != ' ' {
            let begin = from + if out.is_empty() { lead } else { 0 };
            if let Some(space) = (begin + 1..to).rev().find(|at| letters[*at] == ' ') {
                to = space;
            }
        }
        // A panel too narrow for one letter still moves on.
        let to = to.max((from + 1).min(letters.len()));
        out.push(Piece { from, to, indent, cut });
        from = to;
        while from < letters.len() && letters[from] == ' ' {
            from += 1;
        }
        if last {
            break;
        }
    }
    out
}

/// The letters `from` up to `to` of a line that has its colors already.
fn part_of(spans: &[Span<'static>], from: usize, to: usize) -> Vec<Span<'static>> {
    let mut out = Vec::new();
    let mut at = 0;
    for span in spans {
        let length = span.content.chars().count();
        let (a, b) = (from.max(at), to.min(at + length));
        if a < b {
            let text: String = span.content.chars().skip(a - at).take(b - a).collect();
            out.push(Span::styled(text, span.style));
        }
        at += length;
    }
    out
}

/// The view beside the program: its tabs in the border, then registers,
/// memory or the log.
fn draw_view(f: &mut Frame, app: &mut App, th: &Th, area: Rect) {
    let keyboard = app.keyboard();
    panel(f, th, area, if keyboard == Side::Result { SOFT } else { LINE }, None);
    let mut x = area.x + 2;
    // The open view comes first. Tab goes through them in a fixed order.
    let mut tabs = app.views();
    tabs.sort_by_key(|view| *view != app.view);
    for view in tabs {
        let name = match view {
            View::Code(lang) => lang.name(),
            View::Registers => "Registers",
            View::Memory => "Memory",
            View::Output => "Output",
            View::Log => "Log",
        };
        let label = if app.view == view {
            side_title(th, name, th.tab(), Side::Result, keyboard)
        } else {
            Span::styled(format!(" {name} "), th.fg(SOFT))
        };
        let w = text_width(&label.content) as u16;
        if x + w + 2 > area.right() {
            break;
        }
        let mut style = label.style;
        if app.view != view && app.hover == Some(Act::Show(view)) {
            style = style.add_modifier(Modifier::UNDERLINED);
        }
        put(f, x, area.y, w, Span::styled(label.content, style));
        app.hits.push(Hit { rect: Rect::new(x, area.y, w, 1), act: Act::Show(view) });
        x += w + 1;
    }
    let body = inside(area, f.area().height >= ROOMY);
    app.rect_view = body;
    match app.view {
        _ if app.writing && app.views().is_empty() => {
            put(f, body.x + 2, body.y, body.width - 3, "Nothing to show yet.");
        }
        View::Registers => draw_registers(f, app, th, body),
        View::Memory => draw_memory(f, app, th, body),
        View::Output => draw_output(f, app, th, body),
        View::Log => draw_log(f, app, th, body),
        View::Code(Lang::Asm) => draw_running(f, app, th, body),
        View::Code(lang) => draw_translation(f, app, th, lang, body),
    }
}

/// Rows of code in `area`, with the marked one near the middle.
fn draw_code(f: &mut Frame, app: &mut App, th: &Th, area: Rect, rows: &[(Vec<Span<'static>>, bool)], waiting: bool) {
    let height = area.height as usize;
    let last_top = rows.len().saturating_sub(height);
    let marked = rows.iter().position(|(_, marked)| *marked);
    let top = app.code_scroll.unwrap_or_else(|| marked.map_or(0, |at| at.saturating_sub(height / 2))).min(last_top);
    app.code_rows = (top, last_top);
    if app.code_scroll.is_some() {
        app.code_scroll = Some(top);
    }
    let (tone, back) = if waiting { (theme::YELLOW, theme::YELLOW_ROW) } else { (GREEN, ROW) };
    for (i, (spans, marked)) in rows.iter().skip(top).take(height).enumerate() {
        let y = area.y + i as u16;
        let mark = if *marked { th.sym("❯ ", "> ") } else { "  " };
        let mut line = vec![Span::raw(" "), Span::styled(mark, th.fg(tone).add_modifier(Modifier::BOLD))];
        line.extend(spans.iter().cloned());
        put(f, area.x, y, area.width - 1, Line::from(line));
        if *marked {
            fill(f, area.x, y, area.width, th.bg(back));
        }
    }
}

/// The RISC-V that runs for a compiled program: its instructions, with the
/// variable each load and store is about.
fn draw_running(f: &mut Frame, app: &mut App, th: &Th, area: Rect) {
    if !app.assembled() && !app.writing {
        put(f, area.x + 2, area.y, area.width - 3, "Nothing to show yet.");
        return;
    }
    let current = app.current_asm();
    let refused = app.refused.as_ref().and_then(|refused| refused.why.line);
    let scrolled = app.code_scroll;
    let room = area.width as usize - 4;
    let mut rows = Vec::new();
    for (i, line) in app.built.asm.lines().enumerate() {
        let code = explain::code_part(line).trim();
        if code.is_empty() || code.ends_with(':') || code.starts_with('.') || code.contains(": .") {
            continue;
        }
        // While writing, only what the cursor's line became.
        if app.shown_part().is_some() && app.built.lines.get(i) != Some(&Some(app.shown_line)) {
            continue;
        }
        let (op, rest) = code.split_once(char::is_whitespace).unwrap_or((code, ""));
        let mut text = format!("{op:<6}{}", rest.trim()).trim_end().to_string();
        if let Some((_, name)) = line.split_once('#') {
            text = format!("{text}   # {}", name.trim());
        }
        // A refusal is about one line, so show what that line became.
        if refused.is_some() && app.code_scroll == scrolled && app.built.lines.get(i) == Some(&refused) {
            app.code_scroll = Some(rows.len());
        }
        let here = current.is_some_and(|(at, _)| at == i + 1);
        rows.push((line_spans(&fit(&text, room, th.unicode), Lang::Asm, th), here));
    }
    if rows.is_empty() && app.writing {
        rows.push((vec![Span::styled("No instructions for this line.", th.fg(SOFT))], false));
    }
    let rows = soften(rows, app.behind(), th);
    draw_code(f, app, th, area, &rows, current.is_some_and(|(_, waiting)| waiting));
    app.code_scroll = if refused.is_some() { scrolled } else { app.code_scroll };
}

/// The last good translation goes soft while the program has an error.
fn soften(rows: Vec<(Vec<Span<'static>>, bool)>, soft: bool, th: &Th) -> Vec<(Vec<Span<'static>>, bool)> {
    if !soft {
        return rows;
    }
    let plain = |spans: Vec<Span<'static>>| spans.into_iter().map(|span| Span::styled(span.content, th.fg(SOFT))).collect();
    rows.into_iter().map(|(spans, marked)| (plain(spans), marked)).collect()
}

/// The program in another language, or why it has none.
fn draw_translation(f: &mut Frame, app: &mut App, th: &Th, lang: Lang, area: Rect) {
    let room = area.width as usize - 4;
    let rows: Vec<(Vec<Span<'static>>, bool)> = match app.translation(lang) {
        None => vec![(vec![Span::raw("Nothing to show yet.")], false)],
        Some(Ok(done)) => done.text.lines().map(|line| (line_spans(&fit(&line.replace('\t', "    "), room, th.unicode), lang, th), false)).collect(),
        Some(Err(why)) => wrap(&format!("This program can't become {} yet. {}", lang.name(), why.text), room)
            .into_iter()
            .map(|line| (vec![Span::raw(line)], false))
            .collect(),
    };
    let rows = soften(rows, app.behind(), th);
    draw_code(f, app, th, area, &rows, false);
}

/// The program's own registers first; paging down shows the rest.
fn draw_registers(f: &mut Frame, app: &mut App, th: &Th, area: Rect) {
    let room = area.width - 3;
    let Some(snap) = &app.snap else {
        put(f, area.x + 2, area.y, room, "Nothing to show yet.");
        return;
    };
    let rows = area.height as usize;
    let written = |r: u8| snap.view.reg_writes.iter().find(|w| w.reg == r);
    let compiled = app.lang.compiled();
    // A compiler's own bookkeeping, ra and sp, comes after the values.
    let (mut mine, rest): (Vec<u8>, Vec<u8>) = (1..32).partition(|r| app.names.mentions(*r) && !(compiled && *r < 3));
    if compiled {
        mine.sort_by_key(|r| (!(10..18).contains(r), *r));
    }
    let own = mine.len();
    let order: Vec<u8> = mine.into_iter().chain(rest).chain([0]).collect();
    app.register_last_row = order.len().saturating_sub(rows);
    // Keep a register that just changed in sight.
    if let Some(at) = app.follow_register.and_then(|r| order.iter().position(|o| *o == r)) {
        if at < app.register_row {
            app.register_row = at;
        } else if at >= app.register_row + rows {
            app.register_row = at + 1 - rows;
        }
    }
    app.register_row = app.register_row.min(app.register_last_row);
    let top = app.register_row;
    // At rest, only what the program uses.
    let shown = if top == 0 && own < rows && own > 0 { own } else { rows };
    let show = |v: u64| {
        let signed = machine::signed(v, app.xlen);
        if app.reg_hex {
            crate::run::hex(v, app.xlen)
        } else if compiled && signed.unsigned_abs() < 1_000_000 {
            signed.to_string()
        } else {
            snap.value(v)
        }
    };
    let answer = app.answer.filter(|_| snap.halted);
    for (row, reg) in order.iter().skip(top).take(shown).enumerate() {
        let y = area.y + row as u16;
        let now = snap.registers.get(*reg as usize).copied().unwrap_or(0);
        let mut spans = vec![Span::styled(format!("{:<6}", app.names.name(*reg)), th.fg(theme::REGISTERS))];
        // The answer is what the whole program changed, from 0 at the start.
        let change = match written(*reg) {
            _ if answer == Some(*reg) => Some((0, now)),
            write => write.map(|w| (w.before, w.after)),
        };
        match change {
            Some((before, after)) => {
                let new = Span::styled(show(after), th.fg(GREEN).add_modifier(Modifier::BOLD));
                let old = format!("{} ", show(before));
                let mut used = 6 + text_width(&new.content) + if before != after { 2 } else { 0 };
                if before != after && used + old.len() < room as usize {
                    used += old.len();
                    spans.push(Span::raw(old));
                }
                if before != after {
                    spans.push(Span::raw(format!("{} ", th.sym("→", "->"))));
                }
                spans.push(new);
                let note = "   the answer";
                if answer == Some(*reg) && used + note.len() <= room as usize {
                    spans.push(Span::styled(note, th.fg(SOFT)));
                }
                put(f, area.x + 2, y, room, Line::from(spans));
                fill(f, area.x, y, area.width, th.bg(ROW));
            }
            None => {
                spans.push(Span::raw(show(now)));
                put(f, area.x + 2, y, room, Line::from(spans));
            }
        }
    }
}

/// One word per row, in the same number style as the registers.
fn draw_memory(f: &mut Frame, app: &mut App, th: &Th, area: Rect) {
    let room = area.width - 3;
    let Some(p) = &app.pipeline else {
        put(f, area.x + 2, area.y, room, "Nothing to show yet.");
        return;
    };
    let rows = area.height as usize;
    let bytes = p.read_memory(app.mem_addr, rows * 4);
    for (row, word) in bytes.chunks_exact(4).enumerate() {
        let value = u64::from(u32::from_le_bytes([word[0], word[1], word[2], word[3]]));
        let shown = if app.reg_hex { crate::run::hex(value, 32) } else { machine::short_value(value, 32) };
        let addr = machine::addr(app.mem_addr.wrapping_add(row as u64 * 4));
        let line = Line::from(vec![Span::styled(addr, th.fg(SOFT)), Span::raw(format!("  {shown}"))]);
        put(f, area.x + 2, area.y + row as u16, room, line);
    }
}

fn draw_log(f: &mut Frame, app: &mut App, th: &Th, area: Rect) {
    let room = area.width as usize - 3;
    let mut lines: Vec<Line<'static>> = Vec::new();
    for entry in &app.log {
        let (first, style) = match entry.kind {
            "cmd" => (th.sym("❯ ", "> "), th.strong()),
            "success" => (th.sym("✓ ", "ok "), Style::new()),
            "error" => ("", th.fg(theme::RED)),
            _ => ("", Style::new()),
        };
        let text = if entry.kind == "instr" { finished(&entry.text, app, th) } else { entry.text.clone() };
        let whole = format!("{first}{text}");
        for line in if text_width(&whole) <= room { vec![whole] } else { wrap(&whole, room) } {
            lines.push(Line::from(Span::styled(fit(&line, room, th.unicode), style)));
        }
    }
    let rows = area.height as usize;
    app.log_scroll = app.log_scroll.min(lines.len().saturating_sub(rows));
    let end = lines.len() - app.log_scroll;
    for (row, line) in lines.drain(end.saturating_sub(rows)..end).enumerate() {
        put(f, area.x + 2, area.y + row as u16, room as u16, line);
    }
}

/// The engine's "add t2, t1, t0  x7: 0 -> 13", with the program's names.
fn finished(text: &str, app: &App, th: &Th) -> String {
    let Some((instr, change)) = text.rsplit_once("  ") else { return text.to_string() };
    let Some((reg, values)) = change.split_once(": ") else { return text.to_string() };
    let reg = explain::reg_index(reg).map_or_else(|| reg.to_string(), |r| app.names.name(r));
    format!("{instr}  {reg}: {}", values.replace("->", th.sym("→", "->")))
}

/// How many printed lines the result shows.
const PRINTED_ROWS: usize = 3;

/// What the program printed. The rows this step printed on are filled.
fn draw_output(f: &mut Frame, app: &mut App, th: &Th, area: Rect) {
    let text = app.snap.as_ref().map(|s| s.printed.clone()).unwrap_or_default();
    if text.is_empty() {
        put(f, area.x + 2, area.y, area.width - 3, Span::styled("Nothing is printed yet.", th.fg(SOFT)));
        return;
    }
    let room = area.width as usize - 3;
    let fresh = app.fresh.map_or(usize::MAX, |(from, _)| from);
    let mut rows: Vec<(String, bool)> = Vec::new();
    let mut at = 0;
    for line in text.split_inclusive('\n') {
        at += line.len();
        let shown = explain::printed_lines(line).pop().unwrap_or_default();
        let letters: Vec<char> = shown.chars().collect();
        let mut row = String::new();
        for c in letters {
            if text_width(&row) + text_width(c.encode_utf8(&mut [0; 4])) > room {
                rows.push((std::mem::take(&mut row), at > fresh));
            }
            row.push(c);
        }
        rows.push((row, at > fresh));
    }
    let height = area.height as usize;
    let last_top = rows.len().saturating_sub(height);
    // The end is the newest part. Scrolling starts from there.
    let top = app.code_scroll.map_or(last_top, |top| top.min(last_top));
    app.code_rows = (top, last_top);
    if app.code_scroll.is_some() {
        app.code_scroll = Some(top);
    }
    for (i, (row, new)) in rows.into_iter().skip(top).take(height).enumerate() {
        let y = area.y + i as u16;
        put(f, area.x + 2, y, room as u16, row);
        if new {
            fill(f, area.x, y, area.width, th.bg(ROW));
        }
    }
}

/// The rows the program and its view keep when a result needs room.
const SMALLEST_BODY: u16 = 6;

/// How the program ended, and what to do next, with at most `shown` of the
/// lines it printed.
fn result_lines(app: &mut App, th: &Th, room: usize, sentence: &str, shown: usize) -> Vec<Line<'static>> {
    let green = th.fg(GREEN).add_modifier(Modifier::BOLD);
    // "t2 is 13. 3 instructions ran in 7 cycles, with no waiting."
    let (answer, counts) = sentence.split_once(". ").unwrap_or((sentence, ""));
    let answer = format!("{}.", answer.trim_end_matches('.'));
    let mut lines = Vec::new();
    let printed = app.snap.as_ref().map(|s| explain::printed_lines(&s.printed)).unwrap_or_default();
    if !printed.is_empty() {
        lines.push(Line::from(Span::styled("It printed:", green)));
        let more = printed.len().saturating_sub(shown);
        for line in printed.iter().take(shown) {
            lines.push(Line::from(format!("  {}", fit(line, room - 2, th.unicode))));
        }
        if more > 0 {
            let and = if shown > 0 { "and " } else { "" };
            let other = if shown > 0 { "more " } else { "" };
            let text = format!("  {and}{more} {other}{}", if more == 1 { "line" } else { "lines" });
            lines.push(Line::from(Span::styled(text, th.fg(SOFT))));
        }
        lines.extend(wrap(counts, room).into_iter().map(Line::from));
    } else if let (true, Some((ran, cost))) = (app.lang.compiled(), counts.split_once(". ")) {
        let ran = format!("  {ran}.");
        if text_width(&answer) + text_width(&ran) <= room {
            lines.push(Line::from(vec![Span::styled(answer, green), Span::raw(ran)]));
        } else {
            lines.push(Line::from(Span::styled(answer, green)));
            lines.push(Line::from(ran.trim_start().to_string()));
        }
        lines.extend(wrap(cost, room).into_iter().map(Line::from));
    } else {
        lines.push(Line::from(Span::styled(answer, green)));
        lines.extend(wrap(counts, room).into_iter().map(Line::from));
        if let Some(waited) = &app.trial.waited {
            lines.push(Line::from(Span::styled(fit(waited, room, th.unicode), th.fg(theme::YELLOW))));
        }
    }
    // Only offer a language that works for this program and is not open yet.
    let order: &[Lang] = match app.lang {
        Lang::C => &[Lang::Cpp, Lang::Rust],
        Lang::Cpp => &[Lang::Rust, Lang::C],
        Lang::Rust => &[Lang::C, Lang::Cpp],
        Lang::Asm => &[Lang::C, Lang::Cpp, Lang::Rust],
    };
    let next = order.iter().copied().find(|to| !app.is_open(*to) && matches!(app.translation(*to), Some(Ok(_))));
    let mut line = vec![Span::raw("Next: ")];
    if let Some(to) = next {
        line.push(Span::styled(format!("/to {}", to.word()), green));
        line.push(Span::raw(format!(" to see it in {}, or ", to.name())));
    }
    line.push(Span::styled("/examples", green));
    let end = " for another program";
    let used: usize = line.iter().map(|s| text_width(&s.content)).sum();
    line.push(Span::raw(if used + end.len() <= room { end } else { "" }));
    lines.push(Line::from(line));
    lines
}

fn draw_result(f: &mut Frame, th: &Th, area: Rect, lines: Vec<Line<'static>>) {
    let room = area.width as usize - 4;
    let spare = (area.height as usize).saturating_sub(lines.len() + 2);
    let gap = u16::from(f.area().height >= ROOMY && spare > 0);
    let height = (lines.len() as u16 + 2 + gap).min(area.height);
    let area = Rect { height, ..area };
    panel(f, th, area, LINE, Some(title(th, "Result")));
    for (i, line) in lines.into_iter().take((height - 2) as usize).enumerate() {
        put(f, area.x + 3, area.y + 1 + gap + i as u16, room as u16, line);
    }
}

// ---------------------------------------------------------------------------
// Pipeline
// ---------------------------------------------------------------------------

/// The stage at work: the one that has the marked line, or Execute when an
/// instruction is waiting to get there.
fn working_stage(app: &App) -> Option<(&'static str, bool)> {
    let snap = app.snap.as_ref().filter(|s| !s.halted)?;
    if explain::waiting(snap) {
        return Some(("EX", true));
    }
    ["EX", "ID", "IF", "MEM", "WB"]
        .into_iter()
        .find(|name| snap.stages.iter().any(|s| s.name == *name && s.state == StageState::Normal && s.text.is_some()))
        .map(|name| (name, false))
}

/// One stage's instruction in `room` columns, and how to draw it.
fn stage_text(app: &App, th: &Th, name: &str, room: usize) -> (String, Style) {
    let stage = app.snap.as_ref().and_then(|s| s.stages.iter().find(|st| st.name == name));
    // The cycle a wrong guess is found: these instructions stop here.
    if stage.is_some_and(|st| st.state == StageState::Flush && st.text.is_some()) {
        return ("dropped".into(), th.fg(SOFT));
    }
    if working_stage(app).is_some_and(|(at, waiting)| waiting && at == name) {
        return ("waiting".into(), th.fg(theme::YELLOW));
    }
    match stage.filter(|st| st.state == StageState::Normal).and_then(|st| st.text.as_deref()) {
        None => ("empty".into(), th.fg(theme::COMMENTS)),
        Some(t) => (explain::fit_instr(t, room, th.unicode), Style::new()),
    }
}

/// The filled block of the stage at work: (label style, instruction style).
fn block(app: &App, th: &Th, name: &str) -> Option<(Style, Style)> {
    match working_stage(app)? {
        (at, _) if at != name => None,
        (_, true) => Some((th.label(theme::YELLOW), th.bg(theme::YELLOW_ROW))),
        _ => Some((th.label(GREEN), th.bg(ROW).add_modifier(Modifier::BOLD))),
    }
}

/// From 80 columns: five columns, the stage over its instruction.
fn draw_strip(f: &mut Frame, app: &App, th: &Th, y: u16) {
    let each = (f.area().width - 6) / 5;
    for (i, (name, label)) in STAGES.iter().enumerate() {
        let x = 4 + i as u16 * each;
        // The last stage has the rest of the row to itself.
        let last = i + 1 == STAGES.len();
        let mut room = if last { (f.area().width - 3 - x) as usize } else { each as usize - 2 };
        let (mut text, mut style) = stage_text(app, th, name, room);
        if !last && text.ends_with(['…', '~']) {
            // The column beside it is free on this row.
            room += 1;
            (text, style) = stage_text(app, th, name, room);
        }
        put(f, x, y, each - 2, Span::styled(*label, th.fg(SOFT)));
        put(f, x, y + 1, room as u16, Span::styled(text, style));
        if !last {
            put(f, x + each - 2, y, 2, Span::styled(th.sym("→", ">"), th.fg(LINE)));
        }
        if let Some((top, under)) = block(app, th, name) {
            let across = if last { room as u16 + 1 } else { each - 1 };
            fill(f, x - 1, y, across, top);
            fill(f, x - 1, y + 1, across, under);
        }
    }
}

/// Below 80 columns: five short rows.
fn draw_stage_rows(f: &mut Frame, app: &App, th: &Th, y: u16) {
    let width = f.area().width;
    for (i, (name, label)) in STAGES.iter().enumerate() {
        let y = y + i as u16;
        let (text, style) = stage_text(app, th, name, width as usize - 21);
        put(f, 4, y, 12, Span::styled(*label, th.fg(SOFT)));
        put(f, 17, y, width - 20, Span::styled(text, style));
        if let Some((left, right)) = block(app, th, name) {
            fill(f, 3, y, 12, left);
            fill(f, 15, y, width - 18, right);
        }
    }
}

// ---------------------------------------------------------------------------
// Input line and keys
// ---------------------------------------------------------------------------

fn draw_input(f: &mut Frame, app: &App, th: &Th, y: u16) {
    let width = f.area().width;
    let input = &app.command_input;
    let active = !input.is_empty() || app.naming;
    let rule = th.sym("─", "-").repeat(width as usize - 2);
    let rule_style = th.fg(if active { SOFT } else { LINE });
    put(f, 1, y, width - 2, Span::styled(rule.clone(), rule_style));
    put(f, 1, y + 2, width - 2, Span::styled(rule, rule_style));

    if app.typing() {
        let line = vec![
            Span::styled(th.sym("❯ ", "> "), th.fg(SOFT)),
            Span::styled("  Press Esc to come back here, then ", th.fg(SOFT)),
            Span::styled("/copy", th.plain()),
            Span::styled(" your code", th.fg(SOFT)),
        ];
        put(f, 2, y + 1, width - 3, Line::from(line));
        return;
    }
    let hint = if app.naming {
        "a name for the file"
    } else if !active {
        "Type an instruction, or / for commands"
    } else {
        let name = input.strip_prefix('/').and_then(|i| i.strip_suffix(' ')).unwrap_or("");
        COMMANDS.iter().chain(MORE).find(|c| c.name == name).and_then(|c| c.needs).unwrap_or_default()
    };
    let tail = input_tail(input, width as usize - 8).to_string();
    let style = if input.starts_with('/') { th.fg(GREEN) } else { Style::new() };
    let line = Line::from(vec![
        Span::styled(th.sym("❯ ", "> "), th.fg(GREEN).add_modifier(Modifier::BOLD)),
        Span::styled(tail, style),
        Span::styled(" ", Style::new().add_modifier(Modifier::REVERSED)),
        Span::styled(format!(" {hint}"), th.fg(SOFT)),
    ]);
    let used = line.width() as u16;
    put(f, 2, y + 1, width - 3, line);
    if !active {
        draw_quick_commands(f, app, th, y + 1, 2 + used);
    }
}

/// A few commands worth knowing, at the right end of the empty input line.
/// They go when the person types, and when there is no room after `used`.
fn draw_quick_commands(f: &mut Frame, app: &App, th: &Th, y: u16, used: u16) {
    let copy = if app.keyboard() == Side::Result { ("/copy right", "") } else { ("/copy", " your code") };
    let commands = [copy, ("/home", " start screen"), ("/keys", " all keys")];
    let line = |words: bool| {
        let mut spans = Vec::new();
        for (name, what) in commands {
            spans.push(Span::raw(if spans.is_empty() { "" } else { "   " }));
            spans.push(Span::styled(name, th.plain()));
            spans.push(Span::styled(if words { what } else { "" }, th.fg(SOFT)));
        }
        Line::from(spans)
    };
    let end = f.area().width - 2;
    let fits = [line(true), line(false)].into_iter().find(|line| used + 4 + line.width() as u16 <= end);
    if let Some(line) = fits {
        let width = line.width() as u16;
        put(f, end - width, y, width, line);
    }
}

fn key_style(app: &App, th: &Th, act: Act) -> Style {
    let mut style = th.strong();
    if app.hover == Some(act) {
        style = style.add_modifier(Modifier::UNDERLINED);
    }
    if app.pressed == Some(act) {
        style = style.add_modifier(Modifier::REVERSED);
    }
    style
}

/// A key, what it does, and what a click on it does. In a narrow window the
/// ones with a number go, 1 first. The keys page has them.
type Hint = (&'static str, &'static str, Option<Act>, u8);

/// What Enter does to the program, when it does something.
fn enter_hint(app: &App) -> Option<Hint> {
    let what = match app.can_step() {
        _ if app.halted() => "start over",
        true if app.steps_by_line() => "next line",
        true => "step",
        false => return None,
    };
    Some(("Enter", what, Some(Act::Step), 0))
}

/// The keys that do something right now, most useful first.
fn footer_hints(app: &mut App, th: &Th) -> Vec<Hint> {
    let arrows = th.sym("↑ ↓", "Up Down");
    let choose = (arrows, "choose", None, 0);
    let close = ("Esc", "close", Some(Act::Cancel), 0);
    let key = |code| Some(Act::Key(code));
    if let Some(intro) = app.intro {
        let skip = ("Esc", "skip", key(KeyCode::Esc), 0);
        if intro.page == 1 {
            return vec![choose, ("Enter", "continue", key(KeyCode::Enter), 0), skip];
        }
        let mut hints = vec![("Enter", "start", key(KeyCode::Enter), 0)];
        if app.caps.color {
            hints.push((th.sym("←", "<-"), "back", key(KeyCode::Left), 0));
        }
        hints.push(skip);
        return hints;
    }
    if app.help_open {
        return vec![("Esc", "close", Some(Act::Help), 0)];
    }
    if app.popup() == Some(Popup::Examples) {
        return vec![choose, ("Enter", "open", Some(Act::Choice(app.popup_sel)), 0), ("Tab", "language", None, 0), close];
    }
    if app.popup().is_some() {
        return vec![choose, ("Enter", "confirm", Some(Act::Choice(app.popup_sel)), 0), close];
    }
    if app.naming {
        return vec![("Enter", "save", Some(Act::Submit), 0), ("Esc", "cancel", Some(Act::Cancel), 0)];
    }
    if !app.command_input.is_empty() {
        return if !app.suggestions().is_empty() {
            vec![choose, ("Enter", "use it", Some(Act::Submit), 0), close, ("Type", "to filter", None, 0)]
        } else if app.command_input.starts_with('/') {
            vec![("Enter", "confirm", Some(Act::Submit), 0), close]
        } else {
            vec![("Enter", "add it and run", Some(Act::Submit), 0), ("Esc", "cancel", Some(Act::Cancel), 0)]
        };
    }
    let done = ("Esc", "done", Some(Act::StopWriting), 0);
    match app.keyboard() {
        Side::Code => {
            return vec![
                done,
                ("Shift+Tab", "result", key(KeyCode::BackTab), 0),
                ("Tab", "next view", Some(Act::NextView), 0),
                ("Ctrl+S", "save", Some(Act::Save), 0),
            ];
        }
        Side::Result => {
            let mut hints = vec![
                done,
                ("Shift+Tab", "code", key(KeyCode::BackTab), 0),
                (arrows, "scroll", None, 3),
                (th.sym("← →", "<- ->"), "switch view", None, 2),
            ];
            hints.extend(enter_hint(app).map(|(key, what, ..)| (key, what, Some(Act::Key(KeyCode::Enter)), 1)));
            if app.usable() {
                hints.push(("/use", " edit this version", None, 0));
            }
            return hints;
        }
        Side::Stepping => {}
    }
    let mut hints = Vec::new();
    if app.running {
        hints.push(("Space", "pause", Some(Act::RunPause), 0));
    } else {
        hints.extend(enter_hint(app));
        if app.can_step() && app.steps_by_line() {
            hints.push((th.sym("→", "->"), "one cycle", Some(Act::Cycle), 1));
        }
        if app.can_step_back() && !app.halted() {
            hints.push((th.sym("←", "<-"), "back", Some(Act::Back), 4));
        }
        if app.assembled() {
            hints.push(("Space", if app.halted() { "replay" } else { "play" }, Some(Act::RunPause), 3));
        }
    }
    hints.push(("Shift+Tab", "edit", key(KeyCode::BackTab), 0));
    hints.push(("Tab", "next view", Some(Act::NextView), 2));
    hints.push(("/", "commands", Some(Act::Browse), 0));
    hints
}

fn draw_footer(f: &mut Frame, app: &mut App, th: &Th, y: u16) {
    let width = f.area().width;
    let mut hints = footer_hints(app, th);
    let length = |hints: &[Hint]| hints.iter().map(|(k, w, ..)| (text_width(k) + 1 + text_width(w)) as u16).sum::<u16>();
    while 2 + length(&hints) + 2 * (hints.len() as u16 - 1) > width {
        let Some(least) = hints.iter().map(|hint| hint.3).filter(|order| *order > 0).min() else { break };
        hints.retain(|hint| hint.3 != least);
    }
    let words = length(&hints);
    let gaps = hints.len() as u16 - 1;
    // Tighter gaps in a narrow window.
    let gap = (2..=3).rev().find(|g| 2 + words + g * gaps <= width).unwrap_or(1);
    let mut x = 2;
    for (key, what, act, _) in hints {
        let style = act.map_or(th.strong(), |act| key_style(app, th, act));
        let w = (text_width(key) + 1 + text_width(what)) as u16;
        put(f, x, y, w, Line::from(vec![Span::styled(key, style), Span::styled(format!(" {what}"), th.fg(SOFT))]));
        if let Some(act) = act {
            app.hits.push(Hit { rect: Rect::new(x, y, w, 1), act });
        }
        x += w + gap;
    }
}

// ---------------------------------------------------------------------------
// Popups and the commands panel
// ---------------------------------------------------------------------------

/// A panel that ends above row `end`, with `rows` rows inside.
fn popup_panel(f: &mut Frame, th: &Th, end: u16, rows: u16, name: &str) -> Rect {
    let area = Rect::new(1, end - rows - 2, f.area().width - 2, rows + 2);
    f.render_widget(Clear, area);
    panel(f, th, area, SOFT, Some(Span::styled(format!(" {name} "), th.tab())));
    area
}

/// One row of a list: a marker, the name and what it does.
struct Choice<'a> {
    name: &'a str,
    what: &'a str,
    /// Columns for the name.
    column: usize,
    act: Act,
    selected: bool,
}

fn draw_choice(f: &mut Frame, app: &mut App, th: &Th, area: Rect, y: u16, choice: Choice) {
    let Choice { name, what, column, act, selected } = choice;
    let room = area.width as usize - 7;
    let name = fit(name, room, th.unicode);
    let what = fit(what, room.saturating_sub(column), th.unicode);
    let mark = if selected { th.sym("❯ ", "> ") } else { "  " };
    let line = vec![
        Span::styled(mark, th.fg(GREEN).add_modifier(Modifier::BOLD)),
        Span::styled(format!("{name:<column$}"), key_style(app, th, act)),
        Span::styled(what, th.fg(SOFT)),
    ];
    put(f, area.x + 3, y, area.width - 4, Line::from(line));
    let rect = Rect::new(area.x + 1, y, area.width - 2, 1);
    if selected {
        fill(f, rect.x, y, rect.width, th.bg(ROW));
    }
    app.hits.push(Hit { rect, act });
}

/// The question at the bottom of the screen. Returns its first row.
fn draw_popup(f: &mut Frame, app: &mut App, th: &Th, popup: Popup, end: u16) -> u16 {
    if popup == Popup::Examples {
        return draw_examples(f, app, th, end);
    }
    let Rect { width, height, .. } = f.area();
    let mut question = app.question(popup);
    if popup == Popup::Start && height < SHORT {
        question.text = "Pick one to begin.".into();
    }
    let text = if question.text.is_empty() { Vec::new() } else { wrap(&question.text, width as usize - 7) };
    let count = question.choices.len() as u16;
    // Empty rows: under the title and at the bottom, and below the sentence.
    let edge = u16::from(height >= ROOMY);
    let gap = u16::from(height >= SHORT && !text.is_empty());
    let around = text.len() as u16 + 2 * edge + gap;
    // Leave the program a few rows above a long list.
    let most = (end - around - 2).saturating_sub(logo::ROWS + 1 + 4).clamp(3, MOST_CHOICES);
    let visible = count.min(most);
    let sel = (app.popup_sel as u16).min(count - 1);
    let first = (sel + 1).saturating_sub(visible);
    let area = popup_panel(f, th, end, around + visible, &question.title);
    let mut y = area.y + 1 + edge;
    for line in text {
        put(f, area.x + 3, y, area.width - 4, line);
        y += 1;
    }
    y += gap;
    let column = question.choices.iter().map(|(name, _)| text_width(name)).max().unwrap_or(0) + if width >= SIDE_BY_SIDE { 4 } else { 2 };
    for at in first..first + visible {
        let (name, what) = &question.choices[at as usize];
        let act = Act::Choice(at as usize);
        draw_choice(f, app, th, area, y + at - first, Choice { name, what, column, act, selected: at == sel });
    }
    for (more, y) in [(first, area.y), (count - first - visible, area.bottom() - 1)] {
        if more > 0 {
            let label = format!(" {more} more ");
            let w = label.len() as u16;
            put(f, area.right() - 2 - w, y, w, Span::styled(label, th.fg(SOFT)));
        }
    }
    area.y
}

/// The examples in their two groups, and the language they open in.
fn draw_examples(f: &mut Frame, app: &mut App, th: &Th, end: u16) -> u16 {
    let height = f.area().height;
    let edge = u16::from(height >= ROOMY);
    let gap = u16::from(height >= ROOMY);
    let count = EXAMPLES.len() as u16;
    let area = popup_panel(f, th, end, 3 + count + 2 * gap + 2 * edge, "Choose an example");
    let column = if f.area().width >= SIDE_BY_SIDE { 28 } else { 25 };
    let mut y = area.y + 1 + edge;
    let sel = app.popup_sel.min(EXAMPLES.len() - 1);
    let open = app.example_opens_in(sel);
    let mut x = area.x + 3;
    let lead = "Programs open in";
    put(f, x, y, lead.len() as u16, lead);
    x += lead.len() as u16 + 1;
    for lang in EXAMPLES[sel].langs {
        let label = format!(" {} ", lang.name());
        let w = text_width(&label) as u16;
        put(f, x, y, w, Span::styled(label, if *lang == open { th.tab() } else { th.fg(SOFT) }));
        app.hits.push(Hit { rect: Rect::new(x, y, w, 1), act: Act::Opens(*lang) });
        x += w + 1;
    }
    y += 1 + gap;
    for (at, example) in EXAMPLES.iter().enumerate() {
        if at == 0 || at == PROCESSOR_EXAMPLES {
            y += if at == 0 { 0 } else { gap };
            let heading = if at == 0 { "How the processor works" } else { "Programs" };
            put(f, area.x + 3, y, area.width - 4, Span::styled(heading, bold()));
            y += 1;
        }
        let choice = Choice { name: example.title, what: example.what, column, act: Act::Choice(at), selected: at == sel };
        draw_choice(f, app, th, area, y, choice);
        y += 1;
    }
    area.y
}

/// What `/` lists, right above the input. Returns its first row.
fn draw_commands(f: &mut Frame, app: &mut App, th: &Th, end: u16) -> u16 {
    let commands = app.suggestions();
    let edge = u16::from(f.area().height >= ROOMY);
    let rows = commands.len() as u16;
    let area = Rect::new(1, end - rows - 2 - edge, f.area().width - 2, rows + 2 + edge);
    panel(f, th, area, LINE, Some(title(th, "Commands")));
    let count = format!(" {rows} of {} ", COMMANDS.len());
    let w = count.len() as u16;
    put(f, area.right() - 2 - w, area.y, w, Span::styled(count, th.fg(SOFT)));
    for (i, command) in commands.iter().enumerate() {
        let name = format!("/{}", command.name);
        let choice = Choice { name: &name, what: command.hint, column: 14, act: Act::Command(i), selected: app.command_sel == i };
        draw_choice(f, app, th, area, area.y + 1 + i as u16, choice);
    }
    area.y
}

/// Every key, and what it does, in two columns. `side`: the columns are
/// wide. `tight` puts related keys on one row, where there is little room.
fn key_lines(th: &Th, side: bool, tight: bool) -> Vec<(&'static str, &'static str)> {
    let arrows = th.sym("↑ ↓", "Up Down");
    let mut keys = vec![
        ("Enter", "step, next line"),
        (th.sym("← →", "<- ->"), "one cycle"),
        ("Space", "play or pause"),
        ("Tab", "next view"),
        ("Shift+Tab", if side { "between code and result" } else { "code or result" }),
    ];
    keys.extend(if tight {
        vec![(arrows, "scroll, PgUp PgDn more")]
    } else {
        vec![(arrows, "scroll"), ("PgUp PgDn", "scroll a page"), ("Home End", "go to the ends")]
    });
    keys.extend([("/", "commands"), ("?", "this page"), ("Esc", "close, or done"), ("Ctrl+S", "save")]);
    keys.extend(if tight {
        vec![
            ("Ctrl+P", "last input, Ctrl+N next"),
            ("Ctrl+Z", "undo typing, Ctrl+Y redo"),
            ("Ctrl+U", "clear, Ctrl+W one word"),
        ]
    } else {
        vec![
            ("Ctrl+P", "earlier input"),
            ("Ctrl+N", "later input"),
            ("Ctrl+Z", "undo typing"),
            ("Ctrl+Y", "redo typing"),
            ("Ctrl+U", "clear input"),
            ("Ctrl+W", "delete word"),
        ]
    });
    keys.push(("Ctrl+C", "quit"));
    keys
}

/// How to copy, when the mouse selects text and when riscvsim uses it.
const COPYING: &str = "Dragging selects both sides. /copy takes only your code.";
const COPYING_WITH_CLICKS: &str = "Hold Shift, Option or Fn to select text, or type /copy.";

/// The keys, and the commands the panel leaves out. Returns its first row.
fn draw_keys(f: &mut Frame, app: &App, th: &Th, end: u16) -> u16 {
    let Rect { width, height, .. } = f.area();
    let side = width >= SIDE_BY_SIDE && height >= SHORT;
    let keys = key_lines(th, side, side && height < 32);
    let edge = u16::from(height >= ROOMY);
    let strong = th.strong();
    let row = |name: &str, what: &str, column: usize| {
        Line::from(vec![Span::styled(format!("{name:<column$}"), strong), Span::styled(what.to_string(), th.fg(SOFT))])
    };
    let names = |list: &[super::commands::Command]| list.iter().map(|c| format!("/{}", c.name)).collect::<Vec<_>>().join(" ");
    let mut foot = if side { Vec::new() } else { wrap(&format!("Also {}", names(MORE)), width as usize - 7) };
    foot.extend(wrap(&format!("Type / for {}", names(COMMANDS)), width as usize - 7));
    foot.extend(wrap(if app.prefs.mouse { COPYING_WITH_CLICKS } else { COPYING }, width as usize - 7));
    let tall = |list: usize| list.div_ceil(2) as u16;
    let more = if side { tall(MORE.len()) } else { 0 };
    let rows = tall(keys.len()) + edge + more + if side { edge } else { 0 } + foot.len() as u16;
    let area = popup_panel(f, th, end, rows + 2 * edge, "Keys");
    let half = (area.width - 4) / 2;
    let mut y = area.y + 1 + edge;
    // Down the first column, then down the second.
    let mut list = |rows: Vec<Line<'static>>, y: u16| {
        let each = tall(rows.len());
        for (i, line) in rows.into_iter().enumerate() {
            let (across, down) = (i as u16 / each, i as u16 % each);
            put(f, area.x + 3 + across * half, y + down, half, line);
        }
        y + each + edge
    };
    y = list(keys.iter().map(|(key, what)| row(key, what, if side { 12 } else { 11 })).collect(), y);
    if side {
        y = list(MORE.iter().map(|c| row(&format!("/{}", c.name), c.hint, 12)).collect(), y);
    }
    for (i, line) in foot.into_iter().enumerate() {
        let spans: Vec<Span> = line
            .split_inclusive(' ')
            .map(|w| Span::styled(w.to_string(), if w.starts_with('/') && w.trim().len() > 1 { strong } else { th.fg(SOFT) }))
            .collect();
        put(f, area.x + 3, y + i as u16, area.width - 4, Line::from(spans));
    }
    area.y
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::term::Depth;
    use crate::tui::app::{Caps, Clock, Speed};
    use crate::tui::prefs;
    use crate::tui::samples::SAMPLES;
    use crate::tui::theme::Theme;
    use ratatui::backend::TestBackend;
    use ratatui::buffer::Buffer;
    use ratatui::crossterm::event::{KeyCode, MouseButton, MouseEvent, MouseEventKind};
    use ratatui::style::Color;
    use ratatui::Terminal;
    use std::sync::{Arc, Mutex};

    fn sample_app(unicode: bool) -> App {
        let s = &SAMPLES[0];
        let mut app = App::new(
            None,
            s.source.into(),
            s.file.into(),
            false,
            Arc::new(Mutex::new(None)),
            crate::doctor::InstallMethod::Manual,
        );
        app.caps = Caps { color: true, unicode };
        // Never the real directory: snapshots are committed.
        app.working_dir = "projects/riscv".into();
        app.boot();
        app
    }

    /// The frame itself, for tests that look at colors.
    fn cells(app: &mut App, w: u16, h: u16) -> Buffer {
        let mut t = Terminal::new(TestBackend::new(w, h)).unwrap();
        t.draw(|f| draw(f, app)).unwrap();
        t.backend().buffer().clone()
    }

    /// The words on a screen in reading order, without panel edges.
    fn flat(screen: &str) -> String {
        screen.replace(['│', '|'], " ").split_whitespace().collect::<Vec<_>>().join(" ")
    }

    fn render(app: &mut App, w: u16, h: u16) -> String {
        let buf = cells(app, w, h);
        (0..h)
            .map(|y| {
                let mut line = String::new();
                let mut x = 0;
                while x < w {
                    let sym = buf[(x, y)].symbol();
                    line.push_str(sym);
                    // A wide character also covers the cell after it, which
                    // holds no text of its own.
                    x += text_width(sym).max(1) as u16;
                }
                line.trim_end().to_string()
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// The tui decides color and symbols with the same rules as every other
    /// command, and the frame it draws follows that decision.
    #[test]
    fn capabilities_follow_the_shared_terminal_rules() {
        let utf8 = [("LANG", "en_US.UTF-8"), ("TERM", "xterm-256color")];
        // (case, environment, --no-color, want color, want Unicode)
        type Case<'a> = (&'a str, Vec<(&'a str, &'a str)>, bool, bool, bool);
        let cases: Vec<Case> = vec![
            ("utf-8 terminal", utf8.to_vec(), false, true, true),
            ("--no-color", utf8.to_vec(), true, false, true),
            ("NO_COLOR=1", [utf8.as_slice(), &[("NO_COLOR", "1")]].concat(), false, false, true),
            ("NO_COLOR empty", [utf8.as_slice(), &[("NO_COLOR", "")]].concat(), false, true, true),
            ("TERM=dumb", vec![("LANG", "en_US.UTF-8"), ("TERM", "dumb")], false, false, false),
            ("C locale", vec![("LANG", "C"), ("TERM", "xterm")], false, true, false),
        ];
        for (name, vars, flag, want_color, want_unicode) in cases {
            let env = |k: &str| vars.iter().find(|(n, _)| *n == k).map(|(_, v)| v.to_string());
            let caps = Caps::detect_in(&env, flag);
            assert_eq!((caps.color, caps.unicode), (want_color, want_unicode), "{name}");

            let mut app = sample_app(true);
            app.caps = caps;
            app.dismiss_welcome();
            app.step(4);
            let mut t = Terminal::new(TestBackend::new(80, 24)).unwrap();
            t.draw(|f| draw(f, &mut app)).unwrap();
            let buf = t.backend().buffer().clone();
            let colored = buf.content().iter().any(|c| c.fg != Color::Reset || c.bg != Color::Reset);
            assert_eq!(colored, want_color, "{name}: color in the frame");
            let ascii = buf.content().iter().all(|c| c.symbol().is_ascii());
            assert_eq!(ascii, !want_unicode, "{name}: ASCII symbols");
        }
    }

    /// Text renders of the main screens. With RISCVSIM_CAPTURE_DIR set they
    /// are also written out for review.
    #[test]
    fn screens_fit_and_show_the_footer() {
        for (w, h) in [(60u16, 24u16), (80, 24), (92, 29), (120, 40), (160, 40)] {
            let mut app = sample_app(true);
            let start = render(&mut app, w, h);
            for needle in [
                "riscvsim",
                "Watch a processor run your code",
                "How it works",
                "Fetch        get the next instruction",
                "Write back   save the result",
                "❯ Step through an example",
                "Open a file",
                "Browse all commands",
            ] {
                assert!(start.contains(needle), "{needle} missing at {w}x{h}:\n{start}");
            }
            let last = start.lines().last().unwrap();
            assert_eq!(last, "  ↑ ↓ choose   Enter confirm   Esc close");
            assert!(!start.contains("Type an instruction"), "the popup covers the input:\n{start}");
            crate::snapshots::check(&format!("tui.start.{w}x{h}"), &start);
            app.dismiss_welcome();
            app.step(4);
            let main = render(&mut app, w, h);
            let last = main.lines().last().unwrap();
            for hint in ["Enter step", "back", "Space play", "Shift+Tab edit", "/ commands"] {
                assert!(last.contains(hint), "{hint} missing at {w}: {last}");
            }
            assert_eq!(last.contains("Tab next view"), w >= 80, "{last}");
        }
        let mut ascii = sample_app(false);
        ascii.caps.color = false;
        crate::snapshots::check("tui.start.ascii-nocolor.80x24", &render(&mut ascii, 80, 24));
        ascii.dismiss_welcome();
        ascii.step(3);
        let text = render(&mut ascii, 80, 24);
        assert!(text.is_ascii() && !text.contains('?'), "every symbol has an ASCII form:\n{text}");

        let mut tiny = sample_app(true);
        tiny.dismiss_welcome();
        let small = render(&mut tiny, 50, 12);
        assert!(small.contains("needs a bigger window") && small.contains("50x12"), "{small}");
    }

    /// The color of each logo row, after checking that the row is one solid
    /// piece: a background on exactly its columns, and nothing but spaces.
    fn mark_colors(app: &mut App) -> [Color; 4] {
        let buf = cells(app, 80, 24);
        std::array::from_fn(|row| {
            let y = row as u16;
            let (x, w) = logo::bar(y);
            let color = buf[(x, y)].bg;
            assert_ne!(color, Color::Reset);
            for at in 0..logo::TEXT_COLUMN {
                let inside = (x..x + w).contains(&at);
                assert_eq!(buf[(at, y)].symbol(), " ");
                assert_eq!(buf[(at, y)].bg, if inside { color } else { Color::Reset }, "row {y}, column {at}");
            }
            color
        })
    }

    /// The dark theme at full color, which unit tests draw with.
    fn dark(tone: Tone) -> Color {
        Th { color: true, unicode: true, depth: Depth::Full, light: false }.color(tone)
    }

    #[test]
    fn the_logo_is_solid_and_moves_down_a_row_each_cycle() {
        let [l0, l1, l2, l3] = theme::LOGO.map(dark);
        let mut app = sample_app(true);
        app.load_sample(1);
        app.dismiss_welcome();
        assert_eq!(mark_colors(&mut app), [l0, l1, l2, l3]);
        app.step(1);
        assert_eq!(mark_colors(&mut app), [l3, l0, l1, l2]);
        app.step(6);
        assert_eq!(mark_colors(&mut app), [l1, l2, dark(theme::YELLOW), l0], "cycle 7 waits");
        app.step(3);
        assert_eq!(mark_colors(&mut app), [l0, l1, l2, l3], "done is at rest");
        // Without color or without Unicode the rows are plain marks.
        for caps in [Caps { color: false, unicode: true }, Caps { color: true, unicode: false }] {
            app.caps = caps;
            let buf = cells(&mut app, 80, 24);
            for y in 0..logo::ROWS {
                let (x, w) = logo::bar(y);
                for at in 0..logo::TEXT_COLUMN {
                    let cell = &buf[(at, y)];
                    assert_eq!(cell.symbol(), if (x..x + w).contains(&at) { "#" } else { " " });
                    assert_eq!((cell.fg, cell.bg), (Color::Reset, Color::Reset));
                }
            }
        }
    }

    /// Every color depth and both sides of the table.
    fn looks() -> impl Iterator<Item = (Depth, Theme)> {
        [Depth::Full, Depth::Indexed, Depth::Basic].into_iter().flat_map(|depth| [(depth, Theme::Dark), (depth, Theme::Light)])
    }

    #[test]
    fn the_logo_always_has_four_colors() {
        for (depth, theme) in looks() {
            for (name, mut app) in every_screen(FULL) {
                app.depth = depth;
                app.prefs.theme = theme;
                // Below this size a program has one row instead of the logo.
                let buf = cells(&mut app, 92, 29);
                let bars: Vec<Color> = (0..logo::ROWS).map(|row| buf[(logo::bar(row).0, row)].bg).collect();
                if name == "/keys" && bars.contains(&Color::Reset) {
                    continue;
                }
                let different: std::collections::HashSet<Color> = bars.iter().copied().collect();
                assert_eq!(different.len(), 4, "{name}, {depth:?}, {theme:?}: {bars:?}");
                assert!(!different.contains(&Color::Reset), "{name}: {bars:?}");
            }
        }
    }

    #[test]
    fn motion_off_stops_the_logo() {
        let mut app = sample_app(true);
        assert!(app.launching());
        app.prefs.motion = false;
        assert!(!app.launching());
        let rest = theme::LOGO.map(dark);
        assert_eq!(mark_colors(&mut app), rest);
        app.dismiss_welcome();
        app.step(1);
        assert_eq!(mark_colors(&mut app), rest);
        type_line(&mut app, "/motion on");
        assert!(app.prefs.motion);
        type_line(&mut app, "/motion off");
        assert!(!app.prefs.motion);
        type_line(&mut app, "/motion");
        assert!(render(&mut app, 80, 24).contains("It is off now."), "the choices, not an error");
    }

    const POPUPS: [&str; 10] = ["/examples", "/open", "/to", "/speed", "/theme", "/new", "/motion", "/mouse", "/break", "/language"];

    /// Every kind of screen: stepping, waiting, done, an error, each view,
    /// the commands, the keys and each popup.
    fn every_screen(caps: Caps) -> Vec<(String, App)> {
        let app = || {
            let mut app = sample_app(caps.unicode);
            app.caps = caps;
            app
        };
        let ready = || {
            let mut app = app();
            app.dismiss_welcome();
            app
        };
        let mut screens = vec![("start".to_string(), app())];
        for cycle in [0, 1, 5, 20] {
            let mut app = ready();
            app.step(cycle);
            screens.push((format!("cycle {cycle}"), app));
        }
        let mut waiting = ready();
        waiting.load_sample(1);
        waiting.step(7);
        screens.push(("waiting".into(), waiting));
        let mut dropped = ready();
        dropped.load_sample(2);
        while dropped.snap.as_ref().unwrap().view.flushed.is_empty() {
            dropped.step(1);
        }
        screens.push(("dropped".into(), dropped));
        let mut wrong = ready();
        wrong.source = "addi t0, zero, 1\nadd t0 t1\n".into();
        wrong.assemble();
        assert!(!wrong.errors.is_empty());
        screens.push(("error".into(), wrong));
        for line in ["/memory", "/log", "/break 4", "/keys", "/nonsense"].into_iter().chain(POPUPS) {
            let mut app = ready();
            app.step(4);
            type_line(&mut app, line);
            screens.push((line.into(), app));
        }
        // Other languages: stepping, done, a translation, and refusals.
        for (name, at, lines) in [
            ("c", 4, &[][..]),
            ("c done", 4, &["/finish"][..]),
            ("c stack", 7, &["/memory"][..]),
            ("c to rust", 4, &["/to rust"][..]),
            ("c to cpp", 4, &["/to cpp"][..]),
            ("asm to c", 3, &["/restart", "/to c"][..]),
        ] {
            let mut app = ready();
            app.load_example(at, None);
            app.step(56);
            for line in lines {
                type_line(&mut app, line);
            }
            screens.push((name.into(), app));
        }
        let mut rust = ready();
        rust.load_example(6, Some(Lang::Rust));
        rust.step(20);
        screens.push(("rust".into(), rust));
        let mut refused = ready();
        refused.lang = Lang::C;
        refused.source = "int main() {\n    float x = 1;\n    return 0;\n}\n".into();
        refused.assemble();
        assert!(!refused.errors.is_empty());
        screens.push(("refused".into(), refused));
        // Writing: fine, with an error, saving, and leaving.
        for (name, line) in [("writing", "/edit 6"), ("writing error", "/edit 6"), ("naming", "/save"), ("save", "/edit 6"), ("typed mistake", "")] {
            let mut app = ready();
            if name != "typed mistake" {
                app.load_example(7, None);
                type_line(&mut app, line);
            }
            match name {
                "writing error" | "save" => {
                    write(&mut app, "((");
                    app.check();
                    assert!(!app.errors.is_empty());
                }
                "typed mistake" => type_line(&mut app, "adi t0, t0, 1"),
                _ => {}
            }
            if name == "save" {
                ctrl(&mut app, 'c');
            }
            screens.push((name.into(), app));
        }
        // The keyboard on each side, and the first-time pages.
        for (name, times) in [("code side", 1), ("result side", 2)] {
            let mut app = ready();
            app.load_example(7, None);
            app.step(4);
            for _ in 0..times {
                press(&mut app, KeyCode::BackTab);
            }
            screens.push((name.into(), app));
        }
        let mut commands = ready();
        key(&mut commands, '/');
        screens.push(("commands".into(), commands));
        screens
    }

    const FULL: Caps = Caps { color: true, unicode: true };

    /// The green cells of a frame: green letters, and cells filled green.
    fn green_cells(buf: &Buffer, green: Color) -> Vec<(u16, u16)> {
        let area = buf.area;
        (0..area.height)
            .flat_map(|y| (0..area.width).map(move |x| (x, y)))
            .filter(|at| buf[*at].bg == green || (buf[*at].fg == green && buf[*at].symbol() != " "))
            .collect()
    }

    /// Replaces "no_screen_uses_blue_cyan_or_gray": slate and violet are the
    /// design now, and green is what must stay rare.
    #[test]
    fn green_is_only_for_what_happens_now() {
        for (depth, theme) in looks() {
            let th = Th { color: true, unicode: true, depth, light: theme == Theme::Light };
            let green = th.color(GREEN);
            for (name, mut app) in every_screen(FULL) {
                app.depth = depth;
                app.prefs.theme = theme;
                let buf = cells(&mut app, 92, 29);
                let logo = |x: u16, y: u16| y < logo::ROWS && x < logo::TEXT_COLUMN;
                let progress = |x: u16, y: u16| y == 1 && x >= 92 - 26;
                let stage = |x: u16, y: u16| buf[(x, y)].bg == green && x > 2;
                let rest: Vec<(u16, u16)> =
                    green_cells(&buf, green).into_iter().filter(|(x, y)| !logo(*x, *y) && !progress(*x, *y) && !stage(*x, *y)).collect();
                let stepping = name.starts_with("cycle ") && name != "cycle 20" || matches!(name.as_str(), "waiting" | "dropped" | "c" | "rust");
                if stepping {
                    assert!(rest.len() < 12, "{name}, {depth:?}, {theme:?}: {} green cells at {rest:?}", rest.len());
                }
                // Borders, titles, tabs and the keys are never green.
                for (x, y) in green_cells(&buf, green) {
                    let symbol = buf[(x, y)].symbol();
                    assert!(!"╭╮╰╯│─".contains(symbol) || symbol == " ", "{name}, {depth:?}, {theme:?}: a green border at {x},{y}");
                    assert!(y < 28, "{name}, {depth:?}, {theme:?}: a green key at {x},{y}");
                }
            }
        }
    }

    /// Follow every panel from its top left corner all the way round.
    #[test]
    fn every_panel_border_is_closed() {
        for (w, h) in [(60u16, 20u16), (60, 24), (80, 20), (80, 24), (92, 29), (120, 40), (160, 40)] {
            for (name, mut app) in every_screen(FULL) {
                let buf = cells(&mut app, w, h);
                let at = |x: u16, y: u16| buf[(x, y)].symbol();
                let screen = render(&mut app, w, h);
                let mut corners = 0;
                let mut panels = 0;
                for y in 0..h {
                    for x in 0..w {
                        corners += u32::from(["╭", "╮", "╰", "╯"].contains(&at(x, y)));
                        if at(x, y) != "╭" {
                            continue;
                        }
                        panels += 1;
                        let right = (x + 1..w).find(|x| at(*x, y) == "╮").unwrap_or_else(|| panic!("{name} {w}x{h}: open top\n{screen}"));
                        let bottom = (y + 1..h).find(|y| at(x, *y) != "│").unwrap();
                        assert_eq!((at(x, bottom), at(right, bottom)), ("╰", "╯"), "{name} {w}x{h}\n{screen}");
                        assert!((y + 1..bottom).all(|y| at(right, y) == "│"), "{name} {w}x{h}: open side\n{screen}");
                        // Only a title, a tab or "3 more" interrupts an edge.
                        for edge in [y, bottom] {
                            let line: String = (x + 1..right).map(|x| at(x, edge)).collect();
                            assert!(line.starts_with('─') && line.ends_with('─'), "{name} {w}x{h}: {line}");
                        }
                    }
                }
                assert!(panels > 0, "{name} {w}x{h}: no panels\n{screen}");
                assert_eq!(corners, 4 * panels, "{name} {w}x{h}: a cut panel\n{screen}");
            }
        }
    }

    #[test]
    fn no_color_and_ascii_hold_on_every_screen() {
        for (name, mut app) in every_screen(Caps { color: false, unicode: true }) {
            for cell in cells(&mut app, 80, 24).content() {
                assert_eq!((cell.fg, cell.bg), (Color::Reset, Color::Reset), "{name}");
            }
        }
        for color in [false, true] {
            for (name, mut app) in every_screen(Caps { color, unicode: false }) {
                let text = render(&mut app, 80, 24);
                assert!(text.chars().all(|c| c == '\n' || (' '..='~').contains(&c)), "{name}:\n{text}");
                assert!(!text.replace("see this page", "").contains("??"), "{name}:\n{text}");
            }
        }
    }

    #[test]
    fn the_total_is_right_for_every_sample() {
        for (i, sample) in SAMPLES.iter().enumerate() {
            let mut app = ready_app();
            app.load_sample(i);
            let total = app.trial.total.expect(sample.file);
            assert_eq!(app.snap.as_ref().unwrap().cycle, 0, "the count runs a copy");
            app.step(5);
            let screen = render(&mut app, 80, 24);
            assert!(screen.contains(&format!("cycle 5 of {total}")) && screen.contains("━━━"), "{screen}");
            app.step(1000);
            assert!(app.halted());
            assert_eq!(app.snap.as_ref().unwrap().cycle, total, "{}", sample.file);
            // Below 80 columns the count stays and the line goes.
            app.step_back();
            let narrow = render(&mut app, 60, 24);
            assert!(narrow.contains(&format!("cycle {} of {total}", total - 1)) && !narrow.contains('━'), "{narrow}");
        }
    }

    /// Wait for a trial that goes on in the background.
    fn settle(app: &mut App) {
        for _ in 0..3000 {
            app.tick();
            if app.longer_trial.is_none() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        panic!("the trial never came back");
    }

    #[test]
    fn an_endless_program_starts_at_once_and_shows_no_total() {
        let mut app = ready_app();
        app.source = "loop:\naddi t0, t0, 1\nj loop\n".into();
        let start = std::time::Instant::now();
        app.assemble();
        let first = render(&mut app, 80, 24);
        let took = start.elapsed();
        println!("endless program ready in {took:?}");
        assert!(took < std::time::Duration::from_millis(200), "{took:?}");
        assert!(first.contains("            ready\n"), "{first}");
        settle(&mut app);
        app.step(5);
        let screen = render(&mut app, 80, 24);
        assert!(app.trial.total.is_none() && screen.contains("cycle 5\n"), "{screen}");
        assert!(!screen.contains('━'), "{screen}");
    }

    #[test]
    fn a_long_program_gets_its_total_in_the_background() {
        let mut app = ready_app();
        app.source = "li t0, 3000\nloop:\naddi t0, t0, -1\nbne t0, zero, loop\n".into();
        app.assemble();
        assert!(app.trial.total.is_none());
        settle(&mut app);
        let total = app.trial.total.unwrap();
        type_line(&mut app, "/finish");
        assert_eq!((app.halted(), app.snap.as_ref().unwrap().cycle), (true, total));
    }

    #[test]
    fn escape_closes_every_popup_and_changes_nothing() {
        for line in POPUPS {
            let mut app = ready_app();
            app.step(3);
            let speed = app.speed;
            let before = render(&mut app, 80, 24);
            type_line(&mut app, line);
            let open = render(&mut app, 80, 24);
            let keys = if line == "/examples" { "  ↑ ↓ choose   Enter open   Tab language   Esc close" } else { "  ↑ ↓ choose   Enter confirm   Esc close" };
            assert!(app.popup().is_some() && open.ends_with(keys), "{open}");
            assert!(!open.contains("Pipeline") && !open.contains("Type an instruction"), "{open}");
            press(&mut app, KeyCode::Down);
            press(&mut app, KeyCode::Esc);
            assert!(app.popup().is_none());
            assert_eq!(render(&mut app, 80, 24), before, "{line}");
            assert!(app.speed == speed && app.prefs.theme == Theme::Auto);
        }
        let mut app = sample_app(true);
        press(&mut app, KeyCode::Down);
        press(&mut app, KeyCode::Esc);
        assert!(app.gate == Gate::Done && app.file_name == "add-forward.s");
        assert_eq!(app.snap.as_ref().unwrap().cycle, 0);
    }

    #[test]
    fn the_start_choices_lead_somewhere() {
        let mut app = sample_app(true);
        press(&mut app, KeyCode::Down);
        press(&mut app, KeyCode::Enter);
        assert_eq!(app.popup(), Some(Popup::New));
        press(&mut app, KeyCode::Esc);
        press(&mut app, KeyCode::Down);
        press(&mut app, KeyCode::Down);
        press(&mut app, KeyCode::Enter);
        assert_eq!(app.popup(), Some(Popup::Files));
        assert!(render(&mut app, 80, 24).contains("There are no programs in this folder."));
        press(&mut app, KeyCode::Esc);
        assert_eq!(app.popup(), Some(Popup::Start), "back to the first question");
        for _ in 0..3 {
            press(&mut app, KeyCode::Down);
        }
        press(&mut app, KeyCode::Enter);
        let commands = render(&mut app, 80, 24);
        assert!(commands.contains(" Commands ") && commands.contains("❯ /examples"), "{commands}");
    }

    #[test]
    fn open_lists_the_programs_in_the_folder_and_scrolls() {
        let folder = std::env::temp_dir().join(format!("riscvsim-open-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        for i in 0..14 {
            std::fs::write(folder.join(format!("p{i:02}.s")), format!("li a0, {i}\n")).unwrap();
        }
        std::fs::write(folder.join("notes.txt"), "not a program").unwrap();
        let mut app = ready_app();
        app.working_dir = folder.display().to_string();
        type_line(&mut app, "/open");
        // 14 files and "Type a path", 10 at a time.
        let top = render(&mut app, 92, 29);
        assert!(top.contains("❯ p00.s") && top.contains(" 5 more ─╯") && !top.contains("notes.txt"), "{top}");
        for _ in 0..11 {
            press(&mut app, KeyCode::Down);
        }
        let middle = render(&mut app, 92, 29);
        assert!(middle.contains(" 2 more ─╮") && middle.contains("❯ p11.s") && middle.contains(" 3 more ─╯"), "{middle}");
        press(&mut app, KeyCode::Enter);
        std::fs::remove_dir_all(&folder).unwrap();
        assert!(app.popup().is_none() && app.file_name == "p11.s" && app.source == "li a0, 11\n");
    }

    #[test]
    fn speed_and_theme_popups_choose() {
        let mut app = ready_app();
        type_line(&mut app, "/speed");
        assert!(render(&mut app, 80, 24).contains("❯ Normal"), "the usual one is first");
        press(&mut app, KeyCode::Down);
        press(&mut app, KeyCode::Down);
        press(&mut app, KeyCode::Enter);
        assert_eq!(app.speed, Speed::Fast);
        type_line(&mut app, "/theme");
        press(&mut app, KeyCode::Down);
        press(&mut app, KeyCode::Down);
        press(&mut app, KeyCode::Enter);
        assert!(app.prefs.theme == Theme::Light && app.light());
        type_line(&mut app, "/theme dark");
        app.saw_background(Some(true));
        assert!(!app.light(), "a chosen theme wins over the terminal");
        type_line(&mut app, "/theme auto");
        assert!(app.light() && app.ask_background, "auto asks the terminal again");
        type_line(&mut app, "/theme purple");
        assert_eq!((app.prefs.theme, app.popup()), (Theme::Auto, Some(Popup::Theme)), "the choices, not an error");
    }

    #[test]
    fn the_marked_rows_are_filled_across_the_panel() {
        let mut app = ready_app();
        app.step(5);
        let buf = cells(&mut app, 80, 24);
        let row = dark(ROW);
        let filled = |y: u16, from: u16, to: u16| (from..to).all(|x| buf[(x, y)].bg == row);
        // Line 4 on the left, and t0, which just changed, on the right.
        assert!(filled(9, 2, 40) && filled(6, 43, 78), "{}", render(&mut app, 80, 24));
        assert_eq!(buf[(44, 5)].bg, dark(theme::LABEL), "the open tab is a filled label");
        // Execute is a filled block over a darker one.
        assert_eq!((buf[(32, 14)].bg, buf[(32, 15)].bg), (dark(GREEN), row));
        app.load_sample(1);
        app.step(7);
        let buf = cells(&mut app, 80, 24);
        assert_eq!((buf[(32, 14)].bg, buf[(32, 15)].bg), (dark(theme::YELLOW), dark(theme::YELLOW_ROW)));
        assert_eq!(buf[(2, 18)].bg, dark(theme::YELLOW), "the sentence's edge");
    }

    /// The sum program as the design has it, without a comment line.
    const SUM: &str = "int main() {\n    int sum = 0;\n    for (int i = 1; i <= 5; i++) {\n        sum += i;\n    }\n    return sum;\n}\n";
    const GCD: &str = "li   a0, 48\nli   a1, 18\nloop:\nbeqz a1, done\nrem  t0, a0, a1\nmv   a0, a1\nmv   a1, t0\nj    loop\ndone:\necall\n";

    fn program(lang: Lang, name: &str, source: &str) -> App {
        let mut app = ready_app();
        app.lang = lang;
        app.file_name = name.into();
        app.source = source.into();
        app.clear_source_state();
        app.assemble();
        app
    }

    fn cycle(app: &App) -> u64 {
        app.snap.as_ref().unwrap().cycle
    }

    #[test]
    fn the_sum_program_steps_as_designed() {
        let mut app = program(Lang::C, "sum.c", SUM);
        assert_eq!((app.trial.total, app.listing.len()), (Some(119), 30));
        app.step(56);
        assert_eq!(app.current_line(), Some((4, false)));
        assert_eq!(app.variables, [("sum".to_string(), 3), ("i".to_string(), 3)]);
        let screen = render(&mut app, 92, 29);
        assert!(screen.contains("❯  4          sum += i;") && screen.contains("❯ add   t0, t0, t1"), "{screen}");
        assert!(screen.contains("add works out 3 + 3 for line 4. It gets t1 = 3 straight from the lw ahead of it."), "{screen}");
        assert!(screen.contains("    sum 3     i 3\n") && screen.contains("Enter next line   ← back   Space play   Shift+Tab edit"), "{screen}");
        // Both marked rows are filled.
        let buf = cells(&mut app, 92, 29);
        let rows: Vec<&str> = screen.lines().collect();
        let left = rows.iter().position(|l| l.contains("❯  4")).unwrap() as u16;
        let right = rows.iter().position(|l| l.contains("❯ add")).unwrap() as u16;
        assert_eq!((buf[(40, left)].bg, buf[(80, right)].bg), (dark(ROW), dark(ROW)));
        crate::snapshots::check("tui.design.c-step.92x29", &screen);
        for (w, h) in [(60, 24), (80, 24)] {
            crate::snapshots::check(&format!("tui.c.step.{w}x{h}"), &render(&mut app, w, h));
        }
        // Memory opens on the stack, where the variables are.
        app.view = View::Memory;
        let memory = render(&mut app, 92, 40);
        assert_eq!(memory.lines().filter(|l| l.contains("0x7fff") && l.trim_end_matches([' ', '│']).ends_with("  3")).count(), 2, "{memory}");
        app.view = View::Code(Lang::Asm);
        app.finish();
        let done = render(&mut app, 92, 29);
        assert_eq!(cycle(&app), 119);
        for needle in [
            "╭─ Registers ─ RISC-V ─ Memory ─",
            "a0    0 → 15   the answer",
            "The answer is 15.  94 instructions ran in 119 cycles.",
            "It waited 11 cycles for memory and guessed 5 branches wrong.",
            "Next: /to cpp to see it in C++, or /examples for another program",
            "Enter start over   Space replay   Shift+Tab edit   Tab next view   / commands",
        ] {
            assert!(done.contains(needle), "{needle}\n{done}");
        }
        crate::snapshots::check("tui.design.c-done.92x29", &done);
        press(&mut app, KeyCode::Left);
        assert_eq!(app.view, View::Code(Lang::Asm), "going back shows the code again");
    }

    #[test]
    fn enter_moves_to_the_next_line_of_c_and_right_moves_a_cycle() {
        let mut app = program(Lang::C, "sum.c", SUM);
        let mut lines = Vec::new();
        while !app.halted() {
            press(&mut app, KeyCode::Enter);
            lines.push(app.current_line().map(|(line, _)| line));
        }
        // Setup, five times round, and out.
        let round = [Some(4), Some(3)];
        let want: Vec<_> = [Some(1), Some(2), Some(3)].into_iter().chain(round.repeat(5)).chain([Some(6), None]).collect();
        assert_eq!(lines, want);
        app.restart();
        press(&mut app, KeyCode::Right);
        assert_eq!(cycle(&app), 1);
        // One line that never ends does not hold the screen.
        let mut stuck = program(Lang::C, "stuck.c", "int main() {\n    while (1) { }\n    return 0;\n}\n");
        for _ in 0..3 {
            press(&mut stuck, KeyCode::Enter);
        }
        assert!(stuck.notice.as_ref().unwrap().0.contains("still running after 10,000 cycles"));
    }

    #[test]
    fn rust_steps_by_line_and_shows_its_variables() {
        let source = "fn main() {\n    let mut sum = 0;\n    for i in 1..=5 {\n        sum += i;\n    }\n    println!(\"{}\", sum);\n}\n";
        let mut app = program(Lang::Rust, "sum.rs", source);
        let mut lines = Vec::new();
        let mut seen = Vec::new();
        while !app.halted() {
            press(&mut app, KeyCode::Enter);
            lines.extend(app.current_line().map(|(line, _)| line));
            seen.extend(app.variables.iter().map(|(name, value)| format!("{name} {value}")));
            if app.current_line().map(|(line, _)| line) == Some(4) && seen.len() < 6 {
                let screen = render(&mut app, 92, 29);
                for needle in ["❯  4          sum += i;", "Enter next line", "Shift+Tab edit", "sum 0     i 1"] {
                    assert!(screen.contains(needle), "{needle}\n{screen}");
                }
                // Marked: the Rust line, its RISC-V line, and the input.
                assert_eq!(screen.matches('❯').count(), 3, "{screen}");
            }
        }
        lines.dedup();
        assert!(lines.starts_with(&[1, 2, 3, 4, 3, 4]) && lines.contains(&6), "{lines:?}");
        assert!(seen.contains(&"sum 15".to_string()) && seen.contains(&"i 5".to_string()), "{seen:?}");
        // A run can pause on a line of Rust too.
        app.restart();
        type_line(&mut app, "/break 4");
        assert!(app.breakpoints.contains(&4), "{:?}", app.notice);
    }

    #[test]
    fn cpp_with_pointers_is_shown_but_not_used() {
        let source = "void up(int *n) {\n    *n = *n + 1;\n}\n\nint main() {\n    int a = 1;\n    up(&a);\n    return a;\n}\n";
        let says = "This C++ does what your C does. It is for reading and copying, because riscvsim cannot run pointers in C++ yet.";
        let mut app = program(Lang::C, "up.c", source);
        type_line(&mut app, "/to cpp");
        assert_eq!((app.popup(), app.view), (None, View::Code(Lang::Cpp)));
        let screen = flat(&render(&mut app, 92, 29));
        assert!(screen.contains(says) && !screen.contains("can't become"), "{screen}");
        type_line(&mut app, "/use");
        assert_eq!(app.notice.as_ref().unwrap().0, says);
        assert_eq!((app.lang, app.file_name.as_str(), app.source.as_str()), (Lang::C, "up.c", source));
        // Refused for good: the popup and the mark are about line 2.
        let mut app = program(Lang::C, "max.c", "// The first one.\nint max(int *a, int n) { return a[0]; }\nint main() {\n    int v[2] = {4, 5};\n    return max(v, 2);\n}\n");
        type_line(&mut app, "/to rust");
        let screen = render(&mut app, 92, 29);
        assert_eq!(app.popup(), Some(Popup::Refused), "{screen}");
        for needle in ["Line 2 uses a pointer", "❯ Edit line 2", "❯  2  int max(int *a, int n)"] {
            assert!(screen.contains(needle), "{needle}\n{screen}");
        }
    }

    #[test]
    fn variables_belong_to_the_running_call() {
        let mut app = ready_app();
        app.load_example(6, None);
        let mut seen = Vec::new();
        while !app.halted() {
            app.step(1);
            let now = app.variables.clone();
            if !now.is_empty() && seen.last() != Some(&now) {
                seen.push(now);
            }
        }
        let n: Vec<i64> = seen.iter().map(|vars| vars[0].1).collect();
        assert!(seen.iter().all(|vars| vars.len() == 1 && vars[0].0 == "n"));
        assert_eq!(n, [5, 4, 3, 2, 1, 2, 3, 4, 5], "down into the calls and back");
        // Going back gives the same values as going forward did.
        for at in [90, 60, 30] {
            app.restart();
            app.step(at);
            let there = (app.variables.clone(), render(&mut app, 92, 29));
            app.step(40);
            for _ in 0..40 {
                press(&mut app, KeyCode::Left);
            }
            assert_eq!((app.variables.clone(), render(&mut app, 92, 29)), there);
        }
    }

    #[test]
    fn every_example_gives_its_answer_in_every_language_it_offers() {
        println!("example | language | answer | cycles");
        for (at, example) in EXAMPLES.iter().enumerate() {
            assert!(example.langs.contains(&example.lang));
            let built = crate::tui::code::build(example.lang, example.source, example.xlen).unwrap();
            for lang in Lang::ALL {
                // Offered exactly when it translates and the answer survives.
                let works = lang == example.lang
                    || crate::tui::code::translate(example.lang, lang, example.source, &built)
                        .is_ok_and(|done| done.verdict == crate::tui::code::Verdict::Same);
                assert_eq!(example.langs.contains(&lang), works, "{} in {}", example.title, lang.name());
                if !works {
                    continue;
                }
                let mut app = ready_app();
                app.load_example(at, Some(lang));
                assert_eq!((app.lang, app.file_name.as_str()), (lang, format!("{}.{}", example.stem, lang.ending()).as_str()));
                let total = app.trial.total.unwrap_or_else(|| panic!("{} {}: {:?}", example.title, lang.name(), app.errors));
                app.finish();
                assert!(app.halted() && cycle(&app) == total);
                let reg = app.answer.unwrap() as usize;
                let answer = app.snap.as_ref().unwrap().registers[reg] as u32 as i32;
                assert_eq!(i64::from(answer), example.answer, "{} in {}", example.title, lang.name());
                println!("{} | {} | {answer} | {total}", example.title, lang.name());
            }
            if example.lang == Lang::C {
                assert!(example.source.lines().count() < 30);
                // Hello says what it does by itself, so it has no comment.
                let comments = usize::from(example.stem != "hello");
                assert_eq!(example.source.lines().filter(|l| l.contains("//")).count(), comments);
                assert_eq!(example.source.starts_with("// "), comments == 1);
            }
        }
    }

    #[test]
    fn a_refused_program_says_why_and_the_screen_still_works() {
        let mut app = program(Lang::C, "price.c", "int main() {\n    int count = 3;\n    float price = 1.5;\n    return count;\n}\n");
        let screen = render(&mut app, 92, 29);
        assert!(screen.contains("❯  3      float price = 1.5;") && screen.contains("line 3 is not supported"), "{screen}");
        assert!(screen.contains("Line 3: Numbers with a decimal point are not supported. Use int instead."), "{screen}");
        assert!(screen.contains("Nothing to show yet.") && !screen.contains("Pipeline"), "{screen}");
        let buf = cells(&mut app, 92, 29);
        let y = screen.lines().position(|l| l.contains("❯  3")).unwrap() as u16;
        assert_eq!(buf[(40, y)].bg, dark(theme::RED_ROW));
        crate::snapshots::check("tui.design.refused-program.92x29", &screen);
        for code in [KeyCode::Enter, KeyCode::Right, KeyCode::Left, KeyCode::Char(' '), KeyCode::Tab, KeyCode::BackTab, KeyCode::BackTab, KeyCode::Esc] {
            press(&mut app, code);
            render(&mut app, 92, 29);
        }
        for line in ["/to rust", "/use", "/undo", "/finish", "/restart", "/memory", "/log"] {
            type_line(&mut app, line);
            render(&mut app, 80, 24);
        }
        type_line(&mut app, "/examples sum");
        app.step(5);
        assert_eq!(cycle(&app), 5);
    }

    #[test]
    fn a_refused_translation_offers_what_works() {
        let unset = "int main() {\n    int sum = 5;\n    int list[3];\n    list[0] = sum;\n    return list[0];\n}\n";
        let mut app = program(Lang::C, "sum.c", unset);
        type_line(&mut app, "/to rust");
        assert_eq!(app.popup(), Some(Popup::Refused));
        let screen = render(&mut app, 92, 29);
        for needle in [
            " This program can't become Rust yet ",
            "Line 3 has a variable or a list that may have no value yet. Rust needs one first.",
            "❯ Edit line 3",
            "See it in C++ instead",
            " │   li    t0, 5 ",
            "Stay in C",
            "❯  3      int list[3];",
            "            line 3\n",
        ] {
            assert!(screen.contains(needle), "{needle}\n{screen}");
        }
        assert!(!screen.contains("in RISC-V instead"), "{screen}");
        crate::snapshots::check("tui.design.refused.92x29", &screen);
        press(&mut app, KeyCode::Enter);
        assert!(app.writing && app.editor.cursor() == (3, 0) && app.source == unset);
        press(&mut app, KeyCode::Esc);
        type_line(&mut app, "/to rust");
        press(&mut app, KeyCode::Down);
        press(&mut app, KeyCode::Enter);
        assert_eq!(app.view, View::Code(Lang::Cpp));
        assert!(render(&mut app, 92, 29).contains("Same result. This C++ does what your C does."));
        type_line(&mut app, "/to rust");
        press(&mut app, KeyCode::Esc);
        assert!(app.popup().is_none() && app.refused.is_none() && app.view == View::Code(Lang::Cpp));
        // Making the change it suggests really works.
        let mut fixed = program(Lang::C, "sum.c", &unset.replace("list[3]", "list[3] = {0}"));
        type_line(&mut fixed, "/to rust");
        assert_eq!(fixed.view, View::Code(Lang::Rust));
    }

    #[test]
    fn to_c_then_use_keeps_the_answer_and_undo_returns() {
        let mut app = program(Lang::Asm, "gcd.s", GCD);
        type_line(&mut app, "/to c");
        let screen = render(&mut app, 92, 29);
        assert!(screen.contains("╭─ C ─ Registers ─ Memory ─") && screen.contains("           t0 = a0 % a1;"), "{screen}");
        assert!(screen.contains("Same result. This C does what your RISC-V does. Type /use to edit and run it."), "{screen}");
        assert!(screen.contains("            ready\n") && !screen.contains("Pipeline"), "{screen}");
        crate::snapshots::check("tui.design.to-c.92x29", &screen);
        type_line(&mut app, "/use");
        assert_eq!((app.lang, app.file_name.as_str(), app.view), (Lang::C, "gcd.c", View::Code(Lang::Asm)));
        app.finish();
        let answer = |app: &App| app.snap.as_ref().unwrap().registers[10];
        assert_eq!(answer(&app), 6);
        type_line(&mut app, "/undo");
        assert_eq!((app.lang, app.file_name.as_str(), app.source.as_str()), (Lang::Asm, "gcd.s", GCD));
        app.finish();
        assert_eq!(answer(&app), 6);
        type_line(&mut app, "/undo");
        assert_eq!(app.notice.as_ref().unwrap().0, "There is nothing to undo.");
        // C++ and Rust go through C.
        type_line(&mut app, "/to rust");
        assert_eq!(app.view, View::Code(Lang::Rust));
        assert_eq!(app.views(), [View::Registers, View::Memory, View::Code(Lang::C), View::Code(Lang::Rust)]);
        type_line(&mut app, "/use");
        app.finish();
        assert_eq!((app.lang, answer(&app)), (Lang::Rust, 6));
    }

    #[test]
    fn a_translation_that_loses_the_answer_says_so() {
        // The C of this example leaves its result in a variable.
        let mut app = ready_app();
        type_line(&mut app, "/to c");
        let screen = flat(&render(&mut app, 92, 29));
        assert!(screen.contains("it returns 0, not your program's answer"), "{screen}");
        app.load_sample(4);
        type_line(&mut app, "/to c");
        assert!(flat(&render(&mut app, 92, 29)).contains("This C is for reading."));
        type_line(&mut app, "/use");
        assert!(app.lang == Lang::Asm && app.notice.as_ref().unwrap().1 == "err");
    }

    #[test]
    fn examples_open_by_name_and_in_the_chosen_language() {
        let mut app = sample_app(true);
        type_line(&mut app, "/examples");
        let list = render(&mut app, 92, 29);
        crate::snapshots::check("tui.design.example-list.92x29", &list);
        assert!(list.contains("            riscvsim\n") && list.contains("❯ Hello "), "{list}");
        assert!(list.contains("Programs open in  C   C++   Rust   RISC-V  "), "{list}");
        press(&mut app, KeyCode::Up);
        let list = render(&mut app, 92, 29);
        assert!(list.contains("❯ Add up a list") && list.contains("Programs open in  C   RISC-V  "), "only what works:\n{list}");
        press(&mut app, KeyCode::Down);
        press(&mut app, KeyCode::Down);
        press(&mut app, KeyCode::Down);
        assert!(render(&mut app, 92, 29).contains("Programs open in  C   C++   Rust   RISC-V  "));
        press(&mut app, KeyCode::Tab);
        press(&mut app, KeyCode::Tab);
        press(&mut app, KeyCode::Enter);
        assert_eq!((app.lang, app.file_name.as_str(), app.gate), (Lang::Rust, "factorial.rs", Gate::Done));
        for (typed, file) in [("factorial", "factorial.c"), ("binary", "binary-search.c"), ("Bubble sort", "bubble-sort.c"), ("load-use", "load-use.s")] {
            type_line(&mut app, &format!("/examples {typed}"));
            assert_eq!(app.file_name, file);
        }
        type_line(&mut app, "/examples factoral");
        assert!(app.notice.as_ref().unwrap().0.contains("Did you mean /examples factorial?"));
        assert_eq!(app.file_name, "load-use.s");
    }

    #[test]
    fn files_open_in_the_language_of_their_ending() {
        let folder = std::env::temp_dir().join(format!("riscvsim-langs-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let rust = "fn main() -> i32 {\n    return 7;\n}\n";
        let wide = "int main() {\n    long long big = 5000000000;\n    return (int)(big / 1000000000);\n}\n";
        let files = [("a.c", SUM), ("b.cpp", SUM), ("c.cc", SUM), ("d.rs", rust), ("e.s", GCD), ("f.c", wide), ("g.txt", "no")];
        for (name, source) in files {
            std::fs::write(folder.join(name), source).unwrap();
        }
        let mut app = ready_app();
        app.working_dir = folder.display().to_string();
        type_line(&mut app, "/open");
        let list = render(&mut app, 92, 29);
        assert!(["a.c", "b.cpp", "c.cc", "d.rs", "e.s", "f.c"].iter().all(|f| list.contains(f)) && !list.contains("g.txt"), "{list}");
        press(&mut app, KeyCode::Esc);
        for (name, lang, answer) in [("a.c", Lang::C, 15), ("b.cpp", Lang::Cpp, 15), ("c.cc", Lang::Cpp, 15), ("d.rs", Lang::Rust, 7), ("f.c", Lang::C, 5), ("e.s", Lang::Asm, 6)] {
            type_line(&mut app, &format!("/open {}", folder.join(name).display()));
            assert_eq!(app.lang, lang);
            assert_eq!(app.xlen, if name == "f.c" { 64 } else { 32 }, "{name}");
            assert_eq!(render(&mut app, 92, 29).contains("C on 64-bit RISC-V, "), name == "f.c");
            app.finish();
            assert_eq!(app.snap.as_ref().unwrap().registers[10], answer, "{name}");
        }
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn a_pause_on_a_line_of_c_happens_once_each_time_round() {
        let mut app = program(Lang::C, "sum.c", SUM);
        type_line(&mut app, "/break 4");
        let mut pauses = 0;
        while !app.halted() {
            app.finish();
            pauses += u32::from(!app.halted());
        }
        assert_eq!(pauses, 5);
        type_line(&mut app, "/break 5");
        assert_eq!(app.notice.as_ref().unwrap().1, "err", "a closing brace holds no instruction");
    }

    #[test]
    fn a_spelling_suggestion_ends_once() {
        let app = program(Lang::Asm, "typo.s", "adi t0, t0, 1\n");
        assert_eq!(app.sentence().1, "Line 1: unknown instruction 'adi': did you mean 'addi'?");
    }

    /// The four screens the design was drawn at.
    #[test]
    fn design_screens() {
        let mut app = sample_app(true);
        crate::snapshots::check("tui.design.start.92x29", &render(&mut app, 92, 29));
        app.dismiss_welcome();
        app.step(5);
        crate::snapshots::check("tui.design.step.92x29", &render(&mut app, 92, 29));
        key(&mut app, '/');
        crate::snapshots::check("tui.design.commands.92x29", &render(&mut app, 92, 29));
        press(&mut app, KeyCode::Enter);
        crate::snapshots::check("tui.design.examples.92x29", &render(&mut app, 92, 29));
        press(&mut app, KeyCode::Esc);
        app.load_sample(1);
        app.step(7);
        crate::snapshots::check("tui.design.wait.80x24", &render(&mut app, 80, 24));
    }

    /// The start screen fits inside the smallest window, whatever it says.
    #[test]
    fn the_start_screen_fits_at_supported_sizes() {
        for (width, height) in [(60, 20), (80, 24), (150, 44)] {
            let mut app = sample_app(true);
            let text = render(&mut app, width, height);
            let row = |needle: &str| text.lines().position(|l| l.contains(needle)).unwrap_or_else(|| panic!("{needle}\n{text}"));
            assert!(row("version") < row("How it works"));
            assert!(row("Write back") < row("Every instruction") && row("five steps.") < row("Step through an example"), "{text}");
            assert!(row("Browse all commands") < row("Enter confirm"), "{text}");
            // Typing brings the input line back.
            key(&mut app, '/');
            let typing = render(&mut app, width, height);
            assert!(typing.lines().nth(height as usize - 3).unwrap().starts_with("  ❯ /"), "{typing}");
        }
    }

    /// A newer copy that this one hides gets one sentence, and only then.
    #[test]
    fn the_start_screen_says_when_a_newer_copy_is_hidden() {
        for (width, height) in [(60, 20), (80, 24), (120, 40)] {
            let mut app = sample_app(true);
            assert!(!render(&mut app, width, height).contains("newer"));
            *app.newer_copy.lock().unwrap() = Some("9.0.0".into());
            let text = render(&mut app, width, height);
            let said = flat(&text).replace("▀", " ").split_whitespace().collect::<Vec<_>>().join(" ");
            assert!(said.contains("A newer riscvsim (9.0.0) is installed, but this one opens first. /doctor shows how to fix it."), "{text}");
            let row = |needle: &str| text.lines().position(|l| l.contains(needle));
            assert!(row("version") < row("A newer") && row("to fix it.") < row("Step through an example"), "{text}");
            assert!(row("Browse all commands") < row("Enter confirm"), "{text}");
            crate::snapshots::check(&format!("tui.start.newer-copy.{width}x{height}"), &text);
        }
    }

    /// A sample app in the normal stepping state: no welcome, tour or prompt.
    fn ready_app() -> App {
        let mut app = sample_app(true);
        app.dismiss_welcome();
        app
    }

    fn key(app: &mut App, c: char) {
        use ratatui::crossterm::event::{KeyEvent, KeyModifiers};
        app.on_key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE));
    }

    fn save(name: &str, text: &str) {
        if let Some(dir) = std::env::var_os("RISCVSIM_CAPTURE_DIR") {
            let dir = std::path::PathBuf::from(dir);
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join(format!("tui.{name}.txt")), text).unwrap();
        }
    }

    #[test]
    fn views_at_80x24_and_120x40() {
        for (w, h) in [(80u16, 24u16), (120, 40)] {
            let mut app = ready_app();
            app.step(4);
            let regs = render(&mut app, w, h);
            // The line in Execute is marked, and the sentence names values.
            assert!(regs.contains("❯  3  addi t1, t0, 3"), "{regs}");
            assert!(flat(&regs).contains("addi works out 5 + 3. t0 comes straight from the instruction ahead"), "{regs}");
            save(&format!("view.registers.{w}x{h}"), &regs);
            app.step(1);
            assert!(render(&mut app, w, h).contains("t0    0 → 5"), "a new value shows the old one too");

            press(&mut app, KeyCode::Tab);
            let mem = render(&mut app, w, h);
            assert!(app.view == View::Memory && mem.contains("0x10000000  0"), "{mem}");
            save(&format!("view.memory.{w}x{h}"), &mem);
            type_line(&mut app, "/memory stack");
            assert!(render(&mut app, w, h).contains("0x7fffff80"));
            press(&mut app, KeyCode::Tab);
            assert_eq!(app.view, View::Code(Lang::C));
            press(&mut app, KeyCode::Tab);
            assert_eq!(app.view, View::Registers);
            press(&mut app, KeyCode::BackTab);
            press(&mut app, KeyCode::BackTab);
            press(&mut app, KeyCode::Left);
            assert_eq!(app.view, View::Code(Lang::C), "left goes to the view before");
            press(&mut app, KeyCode::Right);
            press(&mut app, KeyCode::Esc);
            assert_eq!(app.view, View::Registers);
            type_line(&mut app, "/hex");
            let hex = render(&mut app, w, h);
            assert!(hex.contains("0x00000005"), "{hex}");

            type_line(&mut app, "/log");
            let log = render(&mut app, w, h);
            assert!(log.contains("Log") && log.contains("addi t0, zero, 5  t0: 0 → 5"), "{log}");
            save(&format!("view.log.{w}x{h}"), &log);
            for line in regs.lines().chain(mem.lines()).chain(log.lines()) {
                assert!(text_width(line) <= w as usize);
            }
        }
    }

    #[test]
    fn breakpoints_toggle_and_pause_a_run() {
        let mut app = ready_app();
        type_line(&mut app, "/break 4");
        assert!(app.breakpoints.contains(&4));
        let shot = render(&mut app, 80, 24);
        assert!(shot.contains("●"), "breakpoint mark:\n{shot}");
        save("breakpoint.80x24", &shot);
        // Both ways to run stop before fetching line 4.
        type_line(&mut app, "/finish");
        assert!(!app.halted());
        assert!(app.notice.as_ref().unwrap().0.contains("before line 4"));
        let stopped = app.snap.as_ref().unwrap().cycle;
        type_line(&mut app, "/restart");
        assert!(app.breakpoints.contains(&4), "a restart keeps it");
        app.toggle_run();
        for _ in 0..10 {
            app.tick();
            if app.running {
                std::thread::sleep(std::time::Duration::from_millis(520));
            }
        }
        assert!(!app.running, "the run paused at the breakpoint");
        assert_eq!(app.snap.as_ref().unwrap().cycle, stopped);
        // Toggle off again.
        type_line(&mut app, "/break 4");
        assert!(app.breakpoints.is_empty());
        // A comment line, or no line at all, cannot hold a breakpoint.
        for bad in ["/break 1", "/break 99"] {
            type_line(&mut app, bad);
            assert!(app.breakpoints.is_empty());
            assert_eq!(app.notice.as_ref().unwrap().1, "err", "{bad}");
        }
        // Without a line there is a list of those that can.
        type_line(&mut app, "/break");
        assert!(render(&mut app, 80, 24).contains("❯ Line 2    addi t0, zero, 5"));
        press(&mut app, KeyCode::Down);
        press(&mut app, KeyCode::Enter);
        assert!(app.breakpoints.contains(&3) && app.popup().is_none());
    }

    #[test]
    fn speed_command_and_finish() {
        let mut app = ready_app();
        assert_eq!((app.speed, app.speed.cycles_per_second()), (Speed::Normal, 2));
        type_line(&mut app, "/speed slow");
        assert_eq!((app.speed, app.speed.cycles_per_second()), (Speed::Slow, 1));
        type_line(&mut app, "/speed fast");
        assert_eq!((app.speed, app.speed.cycles_per_second()), (Speed::Fast, 10));
        type_line(&mut app, "/speed warp");
        assert_eq!(app.speed, Speed::Fast, "an unknown speed changes nothing");
        assert!(render(&mut app, 80, 24).contains("It is fast now."));
        type_line(&mut app, "/finish");
        assert!(app.halted() && !app.running);
        // A program that never ends pauses instead of hanging the screen.
        app.source = "loop:\nj loop\n".into();
        app.assemble();
        type_line(&mut app, "/finish");
        assert!(!app.halted() && !app.running);
        assert!(app.notice.as_ref().unwrap().0.contains("Still running"));
    }

    #[test]
    fn help_lists_every_key() {
        for (w, h) in [(60u16, 20u16), (80, 24), (120, 40)] {
            let mut app = ready_app();
            key(&mut app, '?');
            let shot = render(&mut app, w, h);
            for needle in ["Enter", "one cycle", "play or pause", "next view", "Shift+Tab", "/", "?", "Esc", "Ctrl+S", "Ctrl+Z", "Ctrl+Y", "Ctrl+C"]
                .into_iter()
                .map(String::from)
                .chain(COMMANDS.iter().chain(MORE).map(|c| format!("/{}", c.name)))
            {
                assert!(shot.contains(&needle), "{needle} missing at {w}x{h}:\n{shot}");
            }
            save(&format!("help.{w}x{h}"), &shot);
            // The page itself, not only its first rows.
            assert!(shot.contains(" Keys ") && shot.contains("Type / for /examples"), "{shot}");
            assert!(shot.contains("Ctrl+U") && shot.contains("Ctrl+W"), "{shot}");
            assert!(shot.contains("Ctrl+P") && shot.contains("Ctrl+N") && !shot.contains("view before"), "{shot}");
            assert!(flat(&shot).contains("Dragging selects both sides. /copy takes only your code."), "{shot}");
            press(&mut app, KeyCode::Enter);
            assert!(!app.help_open, "any key closes help");
            assert_eq!(app.snap.as_ref().unwrap().cycle, 0, "and only closes it");
        }
    }

    #[test]
    fn the_keys_page_as_designed() {
        let mut app = ready_app();
        app.step(5);
        key(&mut app, '?');
        crate::snapshots::check("tui.design.keys.92x29", &render(&mut app, 92, 29));
        let small = render(&mut app, 80, 24);
        crate::snapshots::check("tui.design.keys.80x24", &small);
        assert!(small.starts_with("            add-forward.s"), "the program's name stays in sight:\n{small}");
    }

    #[test]
    fn redraw_is_fast() {
        let mut app = ready_app();
        app.step(4);
        let mut t = Terminal::new(TestBackend::new(120, 40)).unwrap();
        let start = std::time::Instant::now();
        let frames = 200;
        for _ in 0..frames {
            t.draw(|f| draw(f, &mut app)).unwrap();
        }
        let per = start.elapsed() / frames;
        eprintln!("tui redraw 120x40: {per:?} per frame");
        assert!(per < std::time::Duration::from_millis(50), "{per:?}");
    }

    fn type_line(app: &mut App, text: &str) {
        app.command_input.clear();
        for c in text.chars() {
            key(app, c);
        }
        press(app, KeyCode::Enter);
    }

    fn press(app: &mut App, code: KeyCode) {
        use ratatui::crossterm::event::{KeyEvent, KeyModifiers};
        app.on_key(KeyEvent::new(code, KeyModifiers::NONE));
    }

    #[test]
    fn advertised_start_keys_work_before_the_first_command() {
        for action in [KeyCode::Enter, KeyCode::Right, KeyCode::Tab, KeyCode::Char(' '), KeyCode::Char('?'), KeyCode::Char('/'), KeyCode::Char('q')] {
            let mut app = sample_app(true);
            press(&mut app, action);
            let cycle = app.snap.as_ref().unwrap().cycle;
            match action {
                KeyCode::Enter => assert!(app.gate == Gate::Done && cycle == 0 && app.file_name == "add-forward.s"),
                KeyCode::Tab => assert_eq!(app.view, View::Memory),
                KeyCode::Right => assert_eq!(cycle, 1),
                KeyCode::Char(' ') => assert!(app.running),
                KeyCode::Char('?') => assert!(app.help_open),
                KeyCode::Char('/') => assert!(render(&mut app, 80, 24).contains("/examples")),
                KeyCode::Char('q') => assert!(!app.quit && app.command_input == "q"),
                _ => unreachable!(),
            }
        }
    }

    #[test]
    fn letters_on_an_empty_line_go_into_the_input_and_run_nothing() {
        for c in ('a'..='z').chain('A'..='Z').chain("+-[]=_0123456789".chars()) {
            let mut app = ready_app();
            app.step(2);
            key(&mut app, c);
            assert_eq!(app.command_input, c.to_string());
            assert_eq!(app.snap.as_ref().unwrap().cycle, 2);
            assert!(!app.running && !app.quit && app.popup().is_none() && !app.reg_hex && !app.help_open);
            assert!(app.view == View::Registers && app.speed == Speed::Normal && app.breakpoints.is_empty());
        }
    }

    #[test]
    fn enter_moves_exactly_one_cycle_and_left_undoes_it() {
        let mut app = ready_app();
        let mut seen = vec![render(&mut app, 80, 24)];
        for cycle in 1..=7 {
            press(&mut app, if cycle % 2 == 0 { KeyCode::Right } else { KeyCode::Enter });
            assert_eq!(app.snap.as_ref().unwrap().cycle, cycle);
            seen.push(render(&mut app, 80, 24));
        }
        assert!(app.halted());
        press(&mut app, KeyCode::Right);
        assert_eq!(app.snap.as_ref().unwrap().cycle, 7, "nothing is left to run");
        for cycle in (0..7).rev() {
            press(&mut app, KeyCode::Left);
            assert_eq!(app.snap.as_ref().unwrap().cycle, cycle);
            assert_eq!(render(&mut app, 80, 24), seen[cycle as usize]);
        }
        app.step(7);
        press(&mut app, KeyCode::Enter);
        assert_eq!(render(&mut app, 80, 24), seen[0], "at the end Enter starts over");
    }

    #[test]
    fn the_first_two_examples_end_where_the_lessons_say() {
        let mut app = ready_app();
        app.step(100);
        let snap = app.snap.as_ref().unwrap();
        assert_eq!((snap.cycle, snap.registers[7]), (7, 13));
        let text = render(&mut app, 80, 24);
        assert!(text.contains("            Done\n") && text.contains("cycle 7 of 7") && flat(&text).contains("t2 is 13. 3 instructions ran in 7 cycles, with no waiting."), "{text}");
        assert!(text.contains(" Result ") && text.contains("Next: /to c to see it in C, or /examples for another program"), "{text}");
        crate::snapshots::check("tui.done.80x24", &text);

        app.load_sample(1);
        let mut waits = Vec::new();
        while !app.halted() {
            app.step(1);
            let cycle = app.snap.as_ref().unwrap().cycle;
            if app.current_line().is_some_and(|(_, waiting)| waiting) {
                waits.push(cycle);
                let text = render(&mut app, 80, 24);
                assert!(text.contains("cycle 7 of 10") && text.contains("line 9, waiting"), "{text}");
                assert!(text.contains("add waits one cycle. It needs t1, and lw is still reading it from memory."), "{text}");
            }
        }
        assert_eq!(waits, [7]);
        let snap = app.snap.as_ref().unwrap();
        assert_eq!((snap.cycle, snap.stats.stalls), (10, 1));
        assert!(app.sentence().1.ends_with("ran in 10 cycles, with one wait."));
        assert!(render(&mut app, 80, 24).contains("add waited for t1 while lw read it from memory."));
    }

    #[test]
    fn the_sentence_is_never_empty_and_uses_the_programs_names() {
        for sample in SAMPLES {
            let named = !sample.source.contains("x5");
            let mut app = ready_app();
            app.xlen = sample.xlen;
            app.source = sample.source.into();
            app.assemble();
            loop {
                let (_, text) = app.sentence();
                let cycle = app.snap.as_ref().unwrap().cycle;
                println!("{} {cycle}: {text}", sample.file);
                assert!(!text.trim().is_empty() && text.ends_with('.'), "{} {cycle}: {text}", sample.file);
                assert!(wrap(&text, 58).len() <= 2, "{} {cycle}: too long for two lines: {text}", sample.file);
                let numbered = text.split(|c: char| !c.is_alphanumeric()).any(|w| {
                    w.strip_prefix('x').is_some_and(|n| n.parse::<u8>().is_ok())
                });
                assert!(!(named && numbered), "{} {cycle}: {text}", sample.file);
                let screen = render(&mut app, 80, 24);
                assert!(flat(&screen).contains(&text), "{cycle}:\n{screen}");
                if app.halted() {
                    break;
                }
                app.step(1);
            }
        }
    }

    #[test]
    fn command_picker_filters_scrolls_and_cancels_without_changing_the_program() {
        for (width, height) in [(60, 20), (80, 24), (120, 40)] {
            let mut app = ready_app();
            let original = app.source.clone();
            key(&mut app, '/');
            let menu = render(&mut app, width, height);
            save(&format!("picker.{width}x{height}"), &menu);
            assert!(menu.contains("/examples") && menu.contains("Esc close"), "{menu}");
            assert!(menu.lines().all(|line| text_width(line) <= width as usize));
            press(&mut app, KeyCode::Up);
            assert!(render(&mut app, width, height).contains("❯ /keys"));
            key(&mut app, 'o');
            let filtered = render(&mut app, width, height);
            assert!(filtered.contains("/open") && !filtered.contains("/examples"));
            press(&mut app, KeyCode::Tab);
            assert_eq!(app.command_input, "/open ");
            assert!(render(&mut app, width, height).contains("path to a file"));
            for c in "very-long-directory/".repeat(8).chars().chain("日本語.s".chars()) {
                key(&mut app, c);
            }
            assert!(render(&mut app, width, height).contains("日本語.s"));
            press(&mut app, KeyCode::Esc);
            assert!(app.command_input.is_empty());
            assert_eq!(app.source, original);
            assert_eq!(app.snap.unwrap().cycle, 0);
        }
    }

    #[test]
    fn old_command_names_work_but_are_not_listed() {
        use crate::tui::commands::OLD_NAMES;
        assert!(COMMANDS.iter().chain(MORE).all(|c| !OLD_NAMES.contains(&c.name)));
        let listed: Vec<&str> = COMMANDS.iter().map(|c| c.name).collect();
        assert_eq!(listed, ["examples", "new", "open", "to", "finish", "restart", "speed", "copy", "home", "keys"]);
        let mut app = ready_app();
        type_line(&mut app, "/step");
        assert_eq!(app.snap.as_ref().unwrap().cycle, 1);
        type_line(&mut app, "/back");
        assert_eq!(app.snap.as_ref().unwrap().cycle, 0);
        type_line(&mut app, "/log");
        type_line(&mut app, "/regs");
        assert_eq!(app.view, View::Registers);
        type_line(&mut app, "/run");
        assert!(app.running);
        type_line(&mut app, "/reset");
        assert!(!app.running && app.snap.as_ref().unwrap().cycle == 0);
        type_line(&mut app, "/demo 2");
        assert!(app.running && app.file_name == "load-use.s");
        type_line(&mut app, "/tour");
        assert!(app.gate == Gate::Welcome && app.file_name == "add-forward.s");
        type_line(&mut app, "/exit");
        assert!(app.quit);
    }

    #[test]
    fn selected_commands_and_history_have_separate_arrow_controls() {
        let mut app = ready_app();
        key(&mut app, '/');
        press(&mut app, KeyCode::Enter);
        assert_eq!(app.popup(), Some(Popup::Examples));
        press(&mut app, KeyCode::Down);
        let examples = render(&mut app, 80, 20);
        assert!(examples.contains("❯ Sum 1 to 5") && examples.contains("Enter open"));
        assert!(examples.contains("a loop") && !examples.contains("Enter step"));
        press(&mut app, KeyCode::Enter);
        assert_eq!(app.file_name, "sum.c");
        assert!(!app.running);
        type_line(&mut app, "/step");
        assert_eq!(app.snap.as_ref().unwrap().cycle, 1);
        type_line(&mut app, "/back");
        assert_eq!(app.snap.as_ref().unwrap().cycle, 0);
        type_line(&mut app, "/regs");
        assert!(app.view == View::Registers);
        type_line(&mut app, "/run");
        assert!(app.running);
        key(&mut app, '/');
        assert!(!app.running);
        press(&mut app, KeyCode::Esc);
        ctrl(&mut app, 'p');
        assert_eq!(app.command_input, "/run");
        assert!(app.suggestions().is_empty());
    }

    #[test]
    fn command_clicks_apply_only_to_the_visible_selection() {
        use ratatui::crossterm::event::{KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
        let mut app = sample_app(true);
        key(&mut app, '/');
        render(&mut app, 80, 24);
        let row = app
            .hits
            .iter()
            .find(|h| h.act == Act::Command(0))
            .unwrap()
            .rect;
        for kind in [
            MouseEventKind::Down(MouseButton::Left),
            MouseEventKind::Up(MouseButton::Left),
        ] {
            app.on_mouse(MouseEvent {
                kind,
                column: row.x,
                row: row.y,
                modifiers: KeyModifiers::NONE,
            });
        }
        assert_eq!(app.popup(), Some(Popup::Examples));
        assert!(app.command_input.is_empty());
        assert!(!app.running);
    }

    #[test]
    fn open_preserves_spaces_and_leaves_the_machine_ready_for_stepping() {
        let mut app = ready_app();
        let file = std::env::temp_dir().join(format!("riscvsim  wide  {}.s", std::process::id()));
        std::fs::write(&file, "# xlen=64\nli a0, 1\nslli a0, a0, 40\n").unwrap();
        app.breakpoints.insert(2);
        type_line(&mut app, &format!("/open {}", file.display()));
        std::fs::remove_file(&file).unwrap();
        assert_eq!(app.xlen, 64);
        assert!(app.breakpoints.is_empty());
        assert!(!app.running && app.assembled());
        assert_eq!(app.snap.as_ref().unwrap().cycle, 0);
        app.step(20);
        assert_eq!(app.snap.as_ref().unwrap().registers[10], 1 << 40);
        let finished = render(&mut app, 60, 20);
        assert!(
            finished.contains("replay") && finished.contains("Done"),
            "{finished}"
        );
        // The file is gone, so play again says so; a sample replays.
        key(&mut app, ' ');
        assert!(app.notice.as_ref().unwrap().0.starts_with("Could not read"));
        app.load_sample(4);
        app.step(20);
        key(&mut app, ' ');
        assert!(app.running);
        assert_eq!(app.snap.as_ref().unwrap().cycle, 0);
        assert!(render(&mut app, 60, 20).contains("pause"));
    }

    #[test]
    fn stepping_back_undoes_the_visible_result_and_replay_does_not_duplicate_it() {
        let mut app = ready_app();
        app.step(20);
        assert!(app.sentence().1.contains("t2 is 13"));
        let completions = |app: &App| {
            app.log
                .iter()
                .filter(|l| l.text.contains("program complete"))
                .count()
        };
        assert_eq!(completions(&app), 1);
        app.step_back();
        assert_eq!(completions(&app), 0);
        app.step(1);
        assert_eq!(completions(&app), 1);
        app.restart();
        assert_eq!(completions(&app), 0);
        assert!(app.log.iter().all(|l| l.kind != "instr"));
    }

    #[test]
    fn small_windows_can_show_every_register_without_truncating_values() {
        for (width, height) in [(60, 20), (80, 24), (120, 40)] {
            for mut app in [ready_app(), rv64_app(false)] {
                app.source = (1..32).map(|i| format!("li x{i}, -1\n")).collect();
                app.assemble();
                app.step(100);
                type_line(&mut app, "/hex");
                let value = crate::run::hex(if app.xlen == 32 { u32::MAX as u64 } else { u64::MAX }, app.xlen);
                let mut pages = render(&mut app, width, height);
                assert!(pages.contains("x31") && pages.contains(&value), "the last write is in sight:\n{pages}");
                for code in [KeyCode::PageUp, KeyCode::PageDown] {
                    for _ in 0..32 {
                        press(&mut app, code);
                        pages.push_str(&render(&mut app, width, height));
                    }
                }
                for i in 1..31 {
                    let label = format!("{:<6}{value}", format!("x{i}"));
                    // The answer, x10, is shown as a change instead.
                    let changed = pages.lines().any(|l| l.contains("x10 ") && l.contains(&format!("→ {value}")));
                    assert!(pages.contains(&label) || (i == 10 && changed), "missing {label} at {width}x{height}");
                }
            }
        }
    }

    #[test]
    fn paging_the_log_does_not_move_memory_or_change_execution() {
        let mut app = ready_app();
        app.load_sample(3);
        app.step(100);
        type_line(&mut app, "/log");
        let before = render(&mut app, 80, 24);
        let address = app.mem_addr;
        let cycle = app.snap.as_ref().unwrap().cycle;
        press(&mut app, KeyCode::PageUp);
        assert_ne!(render(&mut app, 80, 24), before);
        press(&mut app, KeyCode::PageDown);
        assert_eq!(render(&mut app, 80, 24), before);
        assert_eq!(app.mem_addr, address);
        assert_eq!(app.snap.as_ref().unwrap().cycle, cycle);
    }

    #[test]
    fn session_suggests_commands_and_keeps_history() {
        use ratatui::crossterm::event::{KeyEvent, KeyModifiers};
        let mut app = ready_app();
        type_line(&mut app, "/srve");
        let last = app.log.last().unwrap().text.clone();
        assert_eq!(last, "Unknown command /srve. Did you mean /serve?");
        type_line(&mut app, "/help");
        assert!(app.help_open);
        app.on_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        press(&mut app, KeyCode::Up);
        assert_eq!(app.command_input, "", "the arrows scroll");
        for (c, line) in [('p', "/help"), ('p', "/srve"), ('n', "/help"), ('n', "")] {
            ctrl(&mut app, c);
            assert_eq!(app.command_input, line);
        }
    }

    // -- writing, saving and pasting -----------------------------------

    fn ctrl(app: &mut App, c: char) {
        use ratatui::crossterm::event::{KeyEvent, KeyModifiers};
        app.on_key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL));
    }

    fn write(app: &mut App, text: &str) {
        for c in text.chars() {
            if c == '\n' { press(app, KeyCode::Enter) } else { key(app, c) }
        }
    }

    fn register(app: &App, reg: usize) -> u64 {
        app.snap.as_ref().unwrap().registers[reg]
    }

    /// A folder of its own for a test that saves.
    fn folder(name: &str) -> std::path::PathBuf {
        let folder = std::env::temp_dir().join(format!("riscvsim-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        folder
    }

    const GCD_C: &str = "int main() {\n    int a = 48;\n    int b = 18;\n    while (b != 0) {\n        int t = b;\n        b = a % b;\n        a = t;\n    }\n    return a;\n}\n";
    const RUST: &str = "fn main() -> i32 {\n    let mut total = 0;\n    for i in 1..6 {\n        total += i;\n    }\n    return total;\n}\n";
    const CPP: &str = "int main() {\n    auto a = 21;\n    bool twice = true;\n    if (twice) {\n        a = a * 2;\n    }\n    return a;\n}\n";

    #[test]
    fn pasted_programs_open_in_their_language_and_run() {
        for (source, lang, answer) in [(GCD_C, Lang::C, 6), (CPP, Lang::Cpp, 42), (RUST, Lang::Rust, 15), (GCD, Lang::Asm, 6)] {
            // At the first question, with it answered, and over a menu.
            for at in 0..3 {
                let mut app = if at == 0 { sample_app(true) } else { ready_app() };
                if at == 2 {
                    key(&mut app, '/');
                }
                app.on_paste(&source.replace('\n', "\r\n").replace("    ", "\t"));
                assert_eq!((app.lang, app.source.as_str(), app.gate), (lang, source, Gate::Done));
                let said = format!("This looks like {0}, so it opened as {0}. Type /language to change that.", lang.name());
                assert_eq!(app.notice.as_ref().unwrap().0, said);
                assert!(flat(&render(&mut app, 80, 24)).contains(&said));
                app.finish();
                assert_eq!(register(&app, 10), answer, "{}", lang.name());
            }
        }
        // The other language, with the same text.
        let mut app = ready_app();
        app.on_paste(GCD_C);
        type_line(&mut app, "/language cpp");
        assert_eq!((app.lang, app.source.as_str(), app.file_name.as_str()), (Lang::Cpp, GCD_C, "pasted.cpp"));
        // One line goes into the input.
        let mut app = ready_app();
        app.on_paste("addi t0, zero, 5\n");
        assert_eq!((app.command_input.as_str(), app.file_name.as_str()), ("addi t0, zero, 5", "add-forward.s"));
        // A program with a mistake is kept, and says what is wrong.
        app.on_paste("int main() {\n    float x = 1;\n    return 0;\n}");
        assert!(app.notice.as_ref().unwrap().0.contains("opened as C. Type /language to change that. Line 2: Numbers"), "{:?}", app.notice);
    }

    #[test]
    fn a_pasted_program_takes_the_place_of_the_starter() {
        let mut app = ready_app();
        type_line(&mut app, "/new c");
        app.on_paste(GCD_C);
        assert!(app.writing && app.source == GCD_C, "{}", app.source);
        ctrl(&mut app, 'z');
        assert_eq!(app.source, crate::tui::code::starter(Lang::C));
        app.on_paste("int c = 1;\nint d = 2;");
        assert!(app.source.contains("int a = 5;int c = 1;\nint d = 2;\n    int b"), "a piece is put in: {}", app.source);
        type_line(&mut app, "");
        let mut app = ready_app();
        type_line(&mut app, "/new c");
        app.on_paste(RUST);
        assert!(app.lang == Lang::Rust && app.source == RUST, "it says it is Rust instead");
    }

    #[test]
    fn a_new_program_starts_from_one_that_works() {
        for (word, lang) in [("c", Lang::C), ("cpp", Lang::Cpp), ("rust", Lang::Rust), ("asm", Lang::Asm)] {
            let mut app = ready_app();
            type_line(&mut app, &format!("/new {word}"));
            assert!(app.writing && app.lang == lang && app.errors.is_empty() && !app.unsaved());
            assert_eq!(app.views().len(), 3, "{word}: {:?}", app.views());
            press(&mut app, KeyCode::Esc);
            assert!(!app.writing && cycle(&app) == 0);
            app.finish();
            assert_eq!(app.snap.as_ref().unwrap().printed.trim_end(), "8", "{word} prints its answer");
        }
        let mut app = sample_app(true);
        type_line(&mut app, "/new");
        let popup = render(&mut app, 92, 29);
        crate::snapshots::check("tui.design.new.92x29", &popup);
        assert!(popup.contains("❯ C         the easiest one to compare with RISC-V") && !popup.contains("How it works"), "{popup}");
        press(&mut app, KeyCode::Down);
        press(&mut app, KeyCode::Down);
        press(&mut app, KeyCode::Enter);
        assert!(app.writing && app.lang == Lang::Rust && app.gate == Gate::Done);
    }

    #[test]
    fn a_broken_line_keeps_the_last_good_right_side_until_it_is_fixed() {
        let mut app = program(Lang::C, "gcd.c", GCD_C);
        type_line(&mut app, "/edit 6");
        press(&mut app, KeyCode::End);
        let good = render(&mut app, 92, 29);
        crate::snapshots::check("tui.design.writing.92x29", &good);
        for needle in ["─ editing ─╮", "            Writing\n", "❯  6          b = a % b;", "╭─ RISC-V ─ C++ ─ Rust ─", "rem   t0, t0, t1", "  ❯   Press Esc to come back here", "  Esc done   Shift+Tab result   Tab next view   Ctrl+S save"] {
            assert!(good.contains(needle), "{needle}\n{good}");
        }
        assert!(good.contains("It works. The right side shows line 6 in RISC-V, and changes as you type."));
        press(&mut app, KeyCode::Backspace);
        assert!(app.errors.is_empty(), "nothing is checked while keys are coming");
        std::thread::sleep(std::time::Duration::from_millis(310));
        app.tick();
        let cursor = app.editor.cursor();
        let broken = render(&mut app, 92, 29);
        crate::snapshots::check("tui.design.writing-error.92x29", &broken);
        assert_eq!(app.errors[0].0, 6, "{:?}", app.errors);
        assert!(broken.contains("    Line 6: ") && broken.contains("rem   t0, t0, t1"), "{broken}");
        let buf = cells(&mut app, 92, 29);
        let y = broken.lines().position(|l| l.contains("rem   t0")).unwrap() as u16;
        assert_eq!(buf[(52, y)].fg, dark(SOFT), "the right side goes soft");
        // Moving the cursor meanwhile changes nothing on the right.
        press(&mut app, KeyCode::Up);
        assert!(render(&mut app, 92, 29).contains("rem   t0, t0, t1"));
        press(&mut app, KeyCode::Down);
        assert_eq!(app.editor.cursor(), cursor);
        key(&mut app, ';');
        app.check();
        assert!(app.errors.is_empty() && app.source == GCD_C);
        assert_eq!(render(&mut app, 92, 29), good);
        press(&mut app, KeyCode::Esc);
        assert!(!app.writing && cycle(&app) == 0 && app.view == View::Code(Lang::Asm));
        app.finish();
        assert_eq!(register(&app, 10), 6);
    }

    #[test]
    fn writing_and_undoing_returns_to_the_starting_text() {
        let mut app = program(Lang::C, "gcd.c", GCD_C);
        type_line(&mut app, "/edit 8");
        press(&mut app, KeyCode::End);
        write(&mut app, "\nif (a > 1) {\na = a + 1;");
        assert!(app.source.contains("    }\n    if (a > 1) {\n        a = a + 1;\n    return a;"), "{}", app.source);
        app.on_paste("\n\tint z;\nint y;");
        assert!(app.unsaved());
        for _ in 0..60 {
            ctrl(&mut app, 'z');
        }
        assert!(app.source == GCD_C && !app.unsaved());
        for _ in 0..60 {
            ctrl(&mut app, 'y');
        }
        assert!(app.source.contains("int y;"));
        // Afterwards /undo takes back the whole visit.
        press(&mut app, KeyCode::Esc);
        type_line(&mut app, "/undo");
        assert_eq!(app.source, GCD_C);
    }

    #[test]
    fn a_click_puts_the_cursor_in_the_program() {
        use ratatui::crossterm::event::{KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
        let mut app = program(Lang::C, "gcd.c", GCD_C);
        let screen = render(&mut app, 92, 29);
        let row = screen.lines().position(|l| l.contains("int b = 18;")).unwrap();
        let column = screen.lines().nth(row).unwrap().chars().position(|c| c == 'b').unwrap();
        app.on_mouse(MouseEvent { kind: MouseEventKind::Down(MouseButton::Left), column: column as u16, row: row as u16, modifiers: KeyModifiers::NONE });
        assert!(app.writing);
        assert_eq!(app.editor.cursor(), (3, 8));
        let buf = cells(&mut app, 92, 29);
        assert!(buf[(column as u16, row as u16)].modifier.contains(Modifier::REVERSED), "the cursor is drawn there");
        assert_eq!(buf[(1, 6)].fg, dark(SOFT), "the panel is bright");
        assert_eq!(buf[(1, 25)].fg, dark(LINE), "and the input's rule is not");
        // A line longer than the panel slides to keep the cursor in sight.
        write(&mut app, &"long ".repeat(20));
        assert!(render(&mut app, 92, 29).contains("long long b = 18") || render(&mut app, 92, 29).contains("long long"));
        for (w, h) in [(60, 20), (80, 24), (120, 40)] {
            render(&mut app, w, h);
        }
    }

    /// Press and let go of the left button at (column, row).
    fn click(app: &mut App, column: u16, row: u16) {
        use ratatui::crossterm::event::KeyModifiers;
        for kind in [MouseEventKind::Down(MouseButton::Left), MouseEventKind::Up(MouseButton::Left)] {
            app.on_mouse(MouseEvent { kind, column, row, modifiers: KeyModifiers::NONE });
        }
    }

    /// The factorial example in C, `cycles` cycles in.
    fn factorial(cycles: usize) -> App {
        let mut app = ready_app();
        type_line(&mut app, "/examples factorial");
        assert_eq!((app.lang, app.file_name.as_str()), (Lang::C, "factorial.c"));
        for _ in 0..cycles {
            press(&mut app, KeyCode::Right);
        }
        app
    }

    #[test]
    fn a_click_in_the_code_and_escape_keep_the_cycle() {
        let mut app = factorial(4);
        let line = app.source.lines().position(|line| line.contains("factorial(5)")).unwrap() + 1;
        type_line(&mut app, &format!("/break {line}"));
        assert!(app.breakpoints.contains(&line), "{:?}", app.notice);
        app.notice = None;
        let log = app.log.len();
        let before = render(&mut app, 80, 24);
        let row = before.lines().position(|l| l.contains("int main")).unwrap() as u16;
        click(&mut app, 20, row);
        assert!(app.writing);
        render(&mut app, 80, 24);
        press(&mut app, KeyCode::Esc);
        assert_eq!((app.writing, cycle(&app)), (false, 4));
        assert_eq!(render(&mut app, 80, 24), before);
        assert!(app.breakpoints.contains(&line) && app.log.len() == log);
        // The same after typing something and taking it back.
        for checked in [false, true] {
            type_line(&mut app, "/registers");
            let before = render(&mut app, 80, 24);
            let log = app.log.len();
            click(&mut app, 20, row);
            write(&mut app, "((");
            if checked {
                app.check();
                assert!(!app.errors.is_empty());
            }
            press(&mut app, KeyCode::Backspace);
            press(&mut app, KeyCode::Backspace);
            press(&mut app, KeyCode::Esc);
            assert_eq!((app.writing, cycle(&app), app.view), (false, 4, View::Registers));
            assert_eq!(render(&mut app, 80, 24), before);
            assert!(app.breakpoints.contains(&line) && app.log.len() == log);
        }
        press(&mut app, KeyCode::Right);
        assert_eq!(cycle(&app), 5, "and it goes on from there");
        // A real change starts over, and says so.
        type_line(&mut app, "/edit 1");
        write(&mut app, " ");
        press(&mut app, KeyCode::Esc);
        assert_eq!(cycle(&app), 0);
        assert_eq!(app.notice.as_ref().unwrap().0, "Your change is in. Press Enter to run it from the start.");
    }

    #[test]
    fn a_click_outside_a_popup_does_nothing() {
        // From the start screen: "Write my own code" and "Open a file".
        for (down, popup) in [(1, Popup::New), (2, Popup::Files)] {
            let mut app = sample_app(true);
            for _ in 0..down {
                press(&mut app, KeyCode::Down);
            }
            press(&mut app, KeyCode::Enter);
            let before = render(&mut app, 80, 24);
            for (x, y) in [(40, 1), (2, 8), (79, 0)] {
                click(&mut app, x, y);
                assert_eq!(app.popup(), Some(popup), "{x},{y}");
                assert_eq!(render(&mut app, 80, 24), before);
            }
        }
        // Over a program: every popup, the keys and the commands.
        for line in POPUPS.into_iter().chain(["/keys", "/"]) {
            let mut app = factorial(4);
            if line == "/" { key(&mut app, '/') } else { type_line(&mut app, line) }
            let before = render(&mut app, 120, 40);
            // The code, the tabs, the panel itself and the last corner.
            for (x, y) in [(20, 8), (75, 5), (0, 20), (119, 39)] {
                click(&mut app, x, y);
                assert_eq!(render(&mut app, 120, 40), before, "{line} at {x},{y}");
            }
            assert_eq!((app.writing, cycle(&app)), (false, 4), "{line}");
        }
    }

    /// Where a person is in a program.
    fn stand(app: &App) -> (u64, View, String) {
        (cycle(app), app.view, app.source.clone())
    }

    #[test]
    fn everything_works_with_the_keyboard_alone() {
        let mut app = sample_app(true);
        app.start_intro();
        assert!(render(&mut app, 80, 24).contains("Which colors look right?"));
        press(&mut app, KeyCode::Enter);
        assert!(render(&mut app, 80, 24).contains("Four keys are all you need."));
        press(&mut app, KeyCode::Enter);
        assert_eq!((app.intro, app.popup()), (None, Some(Popup::Start)));
        type_line(&mut app, "/examples factorial");
        for _ in 0..4 {
            press(&mut app, KeyCode::Right);
        }
        press(&mut app, KeyCode::Tab);
        press(&mut app, KeyCode::Tab);
        let (before, screen) = (stand(&app), render(&mut app, 80, 24));
        assert_eq!((before.0, before.1), (4, View::Memory));
        let line = app.current_line().unwrap().0;
        for side in [Side::Code, Side::Result, Side::Code] {
            press(&mut app, KeyCode::BackTab);
            assert_eq!((app.keyboard(), stand(&app)), (side, before.clone()));
            assert_eq!(app.editor.cursor().0, line, "the cursor is on the current line");
        }
        press(&mut app, KeyCode::Esc);
        assert_eq!((app.keyboard(), stand(&app)), (Side::Stepping, before));
        assert_eq!(render(&mut app, 80, 24), screen);
        // Change a line, and run it to the end.
        press(&mut app, KeyCode::BackTab);
        while !app.editor.lines()[app.editor.cursor().0 - 1].contains("factorial(5)") {
            press(&mut app, KeyCode::Down);
        }
        press(&mut app, KeyCode::End);
        for _ in 0..3 {
            press(&mut app, KeyCode::Backspace);
        }
        write(&mut app, "4);");
        press(&mut app, KeyCode::Esc);
        assert_eq!((cycle(&app), app.keyboard()), (0, Side::Stepping));
        assert!(flat(&render(&mut app, 80, 24)).contains("Your change is in. Press Enter to run it from the start."));
        for _ in 0..400 {
            if app.halted() {
                break;
            }
            press(&mut app, KeyCode::Enter);
        }
        assert_eq!((app.halted(), register(&app, 10)), (true, 24));
    }

    #[test]
    fn the_result_side_moves_through_what_is_shown() {
        let mut app = factorial(4);
        press(&mut app, KeyCode::BackTab);
        press(&mut app, KeyCode::BackTab);
        let start = stand(&app);
        // A row at a time, from what is in sight.
        render(&mut app, 80, 24);
        let (top, last) = app.code_rows;
        press(&mut app, KeyCode::Down);
        render(&mut app, 80, 24);
        assert_eq!(app.code_rows.0, top + 1);
        press(&mut app, KeyCode::End);
        press(&mut app, KeyCode::Up);
        render(&mut app, 80, 24);
        assert_eq!(app.code_rows.0, last - 1);
        press(&mut app, KeyCode::Home);
        render(&mut app, 80, 24);
        assert_eq!(app.code_rows.0, 0);
        press(&mut app, KeyCode::PageDown);
        render(&mut app, 80, 24);
        assert!(app.code_rows.0 > 1);
        // Views in both directions, and back to the first.
        press(&mut app, KeyCode::Right);
        assert_eq!(app.view, View::Registers);
        render(&mut app, 80, 24);
        press(&mut app, KeyCode::End);
        render(&mut app, 80, 24);
        assert!(app.register_row > 0 && app.register_row == app.register_last_row);
        press(&mut app, KeyCode::Home);
        press(&mut app, KeyCode::Tab);
        assert_eq!((app.view, app.register_row), (View::Memory, 0));
        for (code, first) in [(KeyCode::End, "0x7ffffffc"), (KeyCode::Home, "0x7fffff80")] {
            press(&mut app, code);
            assert!(render(&mut app, 80, 24).contains(first));
        }
        press(&mut app, KeyCode::Left);
        press(&mut app, KeyCode::Left);
        assert_eq!((app.keyboard(), stand(&app)), (Side::Result, start));
        // Enter runs a line and Space plays, and the keyboard stays.
        press(&mut app, KeyCode::Enter);
        assert!(cycle(&app) > 4 && app.keyboard() == Side::Result && app.code_scroll.is_none());
        key(&mut app, ' ');
        assert!(app.running);
        key(&mut app, ' ');
        assert!(!app.running);
        // Back in the code, the cursor is on the line that runs now.
        press(&mut app, KeyCode::BackTab);
        assert_eq!(Some(app.editor.cursor().0), {
            press(&mut app, KeyCode::BackTab);
            app.current_line().map(|(line, _)| line)
        });
        key(&mut app, '/');
        assert!(render(&mut app, 80, 24).contains(" Commands "));
        press(&mut app, KeyCode::Esc);
        // A translation that can be used says so, and `/use` takes it.
        type_line(&mut app, "/to rust");
        assert_eq!(app.keyboard(), Side::Result);
        for w in [60, 80, 92, 120] {
            let screen = render(&mut app, w, 24);
            let last = screen.lines().last().unwrap();
            assert!(flat(last).starts_with("Esc done Shift+Tab code") && last.ends_with("/use  edit this version"), "{last}");
        }
        type_line(&mut app, "/use");
        assert_eq!((app.lang, app.keyboard()), (Lang::Rust, Side::Stepping));
    }

    #[test]
    fn a_change_waits_on_the_result_side_until_it_is_run() {
        let edited = || {
            let mut app = factorial(4);
            type_line(&mut app, "/registers");
            press(&mut app, KeyCode::BackTab);
            assert_eq!(app.view, View::Registers);
            write(&mut app, " ");
            app.check();
            press(&mut app, KeyCode::BackTab);
            assert_eq!((app.keyboard(), app.writing, app.view), (Side::Result, true, View::Code(Lang::Cpp)));
            assert!(flat(&render(&mut app, 80, 24)).contains("Your change is not running yet. Press Enter to run it from the start."));
            app
        };
        let mut app = edited();
        press(&mut app, KeyCode::Enter);
        assert!(!app.writing && cycle(&app) > 0 && cycle(&app) < 40 && app.keyboard() == Side::Result);
        // Going back and taking it out returns to the cycle and the view.
        let mut app = edited();
        press(&mut app, KeyCode::BackTab);
        press(&mut app, KeyCode::Backspace);
        press(&mut app, KeyCode::BackTab);
        assert_eq!((cycle(&app), app.view, app.writing), (4, View::Registers, false));
        // `/use` is about the text that is there now.
        let mut app = edited();
        type_line(&mut app, "/use");
        assert_eq!((app.lang, app.writing), (Lang::Cpp, false));
        type_line(&mut app, "/undo");
        type_line(&mut app, "/undo");
        assert!(app.lang == Lang::C && !app.source.contains("  n") && cycle(&app) == 0);
    }

    #[test]
    fn home_and_welcome_return_to_the_same_cycle() {
        for line in ["/home", "/welcome"] {
            for leave in [KeyCode::Enter, KeyCode::Esc] {
                let mut app = factorial(4);
                type_line(&mut app, "/registers");
                let before = render(&mut app, 80, 24);
                type_line(&mut app, line);
                let screen = render(&mut app, 80, 24);
                if line == "/home" {
                    assert!(screen.contains("❯ Continue factorial.c    at cycle 4"), "{screen}");
                    // These would move the program unseen.
                    for code in [KeyCode::Left, KeyCode::PageDown, KeyCode::Home] {
                        press(&mut app, code);
                    }
                } else {
                    assert!(screen.contains("Welcome to riscvsim"), "{screen}");
                    press(&mut app, KeyCode::Down);
                    if leave == KeyCode::Enter {
                        press(&mut app, KeyCode::Up);
                        press(&mut app, KeyCode::Enter);
                    }
                }
                press(&mut app, leave);
                assert_eq!((app.gate, app.popup(), app.intro), (Gate::Done, None, None));
                assert_eq!(render(&mut app, 80, 24), before, "{line}");
            }
        }
        // An instruction typed on the start screen goes on with the program.
        let mut app = ready_app();
        app.step(2);
        type_line(&mut app, "/home");
        type_line(&mut app, "addi t2, t2, 100");
        assert!(app.source.starts_with(SAMPLES[0].source) && app.file_name == "add-forward.s");
        // From the start screen, the pages go back to it.
        let mut app = sample_app(true);
        type_line(&mut app, "/welcome");
        press(&mut app, KeyCode::Esc);
        assert_eq!(app.popup(), Some(Popup::Start));
        assert!(render(&mut app, 80, 24).contains("❯ Step through an example"));
    }

    /// With the mouse off, terminals send the wheel as arrow keys.
    #[test]
    fn a_fast_wheel_never_types_steps_or_runs() {
        type Place = fn(&mut App);
        let places: [(&str, Place); 9] = [
            ("stepping", |_| {}),
            ("registers", |app| type_line(app, "/registers")),
            ("memory", |app| type_line(app, "/memory")),
            ("log", |app| type_line(app, "/log")),
            ("code", |app| press(app, KeyCode::BackTab)),
            ("result", |app| (0..2).for_each(|_| press(app, KeyCode::BackTab))),
            ("popup", |app| type_line(app, "/examples")),
            ("keys", |app| type_line(app, "/keys")),
            ("home", |app| type_line(app, "/home")),
        ];
        for (name, go) in places {
            for code in [KeyCode::Up, KeyCode::Down] {
                for drawn in [false, true] {
                    let mut app = factorial(4);
                    go(&mut app);
                    render(&mut app, 80, 24);
                    let (before, side, popup, help) = (stand(&app), app.keyboard(), app.popup(), app.help_open);
                    for _ in 0..30 {
                        press(&mut app, code);
                        if drawn {
                            render(&mut app, 80, 24);
                        }
                    }
                    assert_eq!((stand(&app), app.keyboard(), app.popup(), app.help_open), (before, side, popup, help), "{name}");
                    assert!(!app.running && app.command_input.is_empty(), "{name}");
                }
            }
        }
        // Half a line in the input stays as it is.
        let mut app = factorial(4);
        type_line(&mut app, "/speed fast");
        key(&mut app, 'a');
        for code in [KeyCode::Up, KeyCode::Down] {
            press(&mut app, code);
            assert_eq!(app.command_input, "a");
        }
        // The next step shows the current line again.
        let (mut app, mut other) = (factorial(4), factorial(4));
        render(&mut app, 80, 24);
        (0..30).for_each(|_| press(&mut app, KeyCode::Down));
        assert_ne!(render(&mut app, 80, 24), render(&mut other, 80, 24));
        press(&mut app, KeyCode::Right);
        press(&mut other, KeyCode::Right);
        assert_eq!(render(&mut app, 80, 24), render(&mut other, 80, 24));
    }

    #[test]
    fn the_side_with_the_keyboard_is_marked() {
        for (times, side) in [(0, "stepping"), (1, "code"), (2, "result")] {
            let mut app = factorial(4);
            (0..times).for_each(|_| press(&mut app, KeyCode::BackTab));
            for (w, h) in [(80u16, 24u16), (120, 40), (60, 24)] {
                let screen = render(&mut app, w, h);
                if times > 0 {
                    crate::snapshots::check(&format!("tui.side.{side}.{w}x{h}"), &screen);
                }
                assert!(screen.lines().all(|line| text_width(line) <= w as usize));
            }
            let buf = cells(&mut app, 80, 24);
            let tone = |on: bool| dark(if on { SOFT } else { LINE });
            assert_eq!((buf[(1, 5)].fg, buf[(42, 5)].fg), (tone(times == 1), tone(times == 2)), "{side}");
            let bold = |x: u16| buf[(x, 5)].modifier.contains(Modifier::BOLD);
            assert_eq!((bold(4), bold(45)), (times != 2, times != 1), "{side}");
            app.caps.color = false;
            let plain = render(&mut app, 80, 24);
            let title = plain.lines().nth(5).unwrap();
            assert_eq!((title.contains("╭─ > C ─"), title.contains("╭─ > RISC-V ─")), (times == 1, times == 2), "{title}");
            if times > 0 {
                crate::snapshots::check(&format!("tui.side.{side}.nocolor.80x24"), &plain);
            }
        }
        // Where only one side fits, it is the one with the keyboard.
        let mut app = factorial(4);
        let mut shown = Vec::new();
        for _ in 0..3 {
            press(&mut app, KeyCode::BackTab);
            let mut t = Terminal::new(TestBackend::new(60, 24)).unwrap();
            let th = Th { color: true, unicode: true, depth: Depth::Full, light: false };
            t.draw(|f| draw_body(f, &mut app, &th, 0, 5)).unwrap();
            let buf = t.backend().buffer().clone();
            shown.push((4..12).map(|x| buf[(x, 0)].symbol()).collect::<String>());
        }
        assert!(shown[0].starts_with("C ─") && shown[1].starts_with("RISC-V") && shown[2] == shown[0], "{shown:?}");
    }

    #[test]
    fn the_footer_keeps_enter_the_sides_and_the_commands() {
        let mut app = factorial(4);
        let mut last = |w: u16| render(&mut app, w, 24).lines().last().unwrap().to_string();
        assert_eq!(last(120), "  Enter next line   → one cycle   ← back   Space play   Shift+Tab edit   Tab next view   / commands");
        assert_eq!(last(92), "  Enter next line   ← back   Space play   Shift+Tab edit   Tab next view   / commands");
        assert_eq!(last(76), "  Enter next line   ← back   Space play   Shift+Tab edit   / commands");
        assert_eq!(last(60), "  Enter next line   ← back   Shift+Tab edit   / commands");
        press(&mut app, KeyCode::BackTab);
        let mut last = |w: u16| render(&mut app, w, 24).lines().last().unwrap().to_string();
        assert_eq!([last(60), last(80)], ["  Esc done   Shift+Tab result   Tab next view   Ctrl+S save"; 2]);
        press(&mut app, KeyCode::BackTab);
        let mut last = |w: u16| render(&mut app, w, 24).lines().last().unwrap().to_string();
        assert_eq!(last(80), "  Esc done   Shift+Tab code   ↑ ↓ scroll   ← → switch view   Enter next line");
    }

    // -- the first-time pages ------------------------------------------

    #[test]
    fn the_first_time_pages_as_designed() {
        for page in [1, 2] {
            for (w, h) in [(80u16, 24u16), (120, 40), (60, 24), (60, 20), (80, 20)] {
                let mut app = sample_app(true);
                app.start_intro();
                if page == 2 {
                    press(&mut app, KeyCode::Enter);
                }
                let screen = render(&mut app, w, h);
                assert!(screen.lines().all(|line| text_width(line) <= w as usize));
                let whole = if page == 1 {
                    ["Write code and watch a processor run it, one step at a time.", "❯ Match my terminal", "❯ 2  int b = a + 7;", "t1   12"]
                } else {
                    ["Four keys are all you need.", "/ see everything riscvsim can do", "always shows the keys that work right now.", "Type /welcome to see this again."]
                };
                for needle in whole {
                    assert!(screen.contains(needle) || flat(&screen).contains(needle), "{needle} at {w}x{h}\n{screen}");
                }
                let count = |mark: char| screen.chars().filter(|c| *c == mark).count();
                assert_eq!((count('╭'), count('╮'), count('╰'), count('╯')), (1, 1, 1, 1), "{screen}");
                let keys = if page == 1 { "  ↑ ↓ choose   Enter continue   Esc skip" } else { "  Enter start   ← back   Esc skip" };
                assert_eq!(screen.lines().last().unwrap(), keys);
                if h != 20 {
                    crate::snapshots::check(&format!("tui.welcome.{page}.{w}x{h}"), &screen);
                }
            }
        }
        // Without color there is one page, and nothing before it.
        for unicode in [true, false] {
            let mut app = sample_app(unicode);
            app.caps.color = false;
            app.start_intro();
            let screen = render(&mut app, 80, 24);
            assert!(screen.contains("The keys") && screen.ends_with("  Enter start   Esc skip"), "{screen}");
            assert!(cells(&mut app, 80, 24).content().iter().all(|cell| (cell.fg, cell.bg) == (Color::Reset, Color::Reset)));
            assert!(unicode || screen.is_ascii());
            press(&mut app, KeyCode::Left);
            assert_eq!(render(&mut app, 80, 24), screen);
            crate::snapshots::check(&format!("tui.welcome.{}.80x24", if unicode { "nocolor" } else { "ascii-nocolor" }), &screen);
            press(&mut app, KeyCode::Enter);
            assert!(app.intro.is_none());
        }
    }

    /// The colors of the logo at twice its size, after checking its shape.
    fn big_mark(app: &mut App) -> [Color; 4] {
        let buf = cells(app, 80, 24);
        std::array::from_fn(|row| {
            let (x, w) = logo::bar(row as u16);
            let (x, w) = (2 + 2 * x, 2 * w);
            let color = buf[(x, 2 * row as u16)].bg;
            assert_ne!(color, Color::Reset);
            for y in [2 * row as u16, 2 * row as u16 + 1] {
                for at in 0..18 {
                    assert_eq!(buf[(at, y)].symbol(), " ");
                    assert_eq!(buf[(at, y)].bg, if (x..x + w).contains(&at) { color } else { Color::Reset }, "{at},{y}");
                }
            }
            color
        })
    }

    #[test]
    fn the_big_logo_is_solid_and_moves_as_at_the_launch() {
        let rest = theme::LOGO.map(dark);
        let mut app = sample_app(true);
        app.start_intro();
        let Clock::Frozen(start) = app.clock else { panic!("unit tests run on a frozen clock") };
        assert!(app.launching() && big_mark(&mut app)[0] == dark(GREEN));
        app.clock = Clock::Frozen(start + std::time::Duration::from_millis(600));
        assert!(!app.launching());
        assert_eq!(big_mark(&mut app), rest);
        app.prefs.motion = false;
        app.start_intro();
        assert!(!app.launching());
        assert_eq!(big_mark(&mut app), rest);
        // A smaller window has the usual one.
        app.intro.as_mut().unwrap().page = 2;
        let buf = cells(&mut app, 79, 24);
        assert_eq!((buf[(1, 0)].bg, buf[(0, 1)].bg, buf[(1, 4)].bg), (rest[0], rest[1], Color::Reset));
    }

    #[test]
    fn a_color_choice_changes_the_whole_page_at_once() {
        let light = |tone| Th { color: true, unicode: true, depth: Depth::Full, light: true }.color(tone);
        let mut app = sample_app(true);
        app.start_intro();
        // The keyword, the number, the current line and the registers.
        let look = |app: &mut App| {
            let buf = cells(app, 80, 24);
            let screen = render(app, 80, 24);
            let row = |text: &str| screen.lines().position(|line| line.contains(text)).unwrap() as u16;
            (buf[(1, 9)].fg, buf[(40, row("int b"))].bg, buf[(6, row("t0 "))].fg, buf[(12, row("t1 "))].fg, buf[(17, row("int a"))].fg)
        };
        let in_dark = (dark(LINE), dark(ROW), dark(theme::REGISTERS), dark(GREEN), dark(theme::NUMBERS));
        let in_light = (light(LINE), light(ROW), light(theme::REGISTERS), light(GREEN), light(theme::NUMBERS));
        assert_eq!(look(&mut app), in_dark);
        press(&mut app, KeyCode::Down);
        press(&mut app, KeyCode::Down);
        assert_eq!(look(&mut app), in_light);
        press(&mut app, KeyCode::Up);
        assert_eq!(look(&mut app), in_dark);
        // Skipping keeps the colors from before the page.
        press(&mut app, KeyCode::Down);
        press(&mut app, KeyCode::Esc);
        assert_eq!(app.prefs.theme, Theme::Auto);
    }

    #[test]
    fn text_on_a_filled_row_can_be_read_in_either_theme() {
        for (theme, light) in [(Theme::Dark, false), (Theme::Light, true)] {
            for depth in [Depth::Full, Depth::Indexed, Depth::Basic] {
                let th = Th { color: true, unicode: true, depth, light };
                let mut app = sample_app(true);
                app.depth = depth;
                app.prefs.theme = theme;
                app.dismiss_welcome();
                app.step(3);
                let buf = cells(&mut app, 92, 29);
                let row: Vec<_> = buf.content.iter().filter(|cell| cell.bg == th.color(ROW)).collect();
                assert!(row.iter().any(|cell| cell.fg == th.color(theme::ON_ROW)));
                assert!(row.iter().all(|cell| cell.fg != Color::Reset && cell.fg != cell.bg));
            }
        }
    }

    #[test]
    fn the_input_line_shows_a_few_commands_until_something_is_typed() {
        let mut app = sample_app(true);
        app.dismiss_welcome();
        let line = |app: &mut App, width: u16| {
            let screen = render(app, width, 29);
            screen.lines().find(|line| line.starts_with("  ❯ ")).unwrap().trim_end().to_string()
        };
        assert!(line(&mut app, 120).ends_with("/copy your code   /home start screen   /keys all keys"));
        assert!(line(&mut app, 80).ends_with("/copy   /home   /keys"));
        assert!(line(&mut app, 60).ends_with("or / for commands"));
        // Every one of them is a command.
        for name in ["copy", "home", "keys"] {
            assert!(COMMANDS.iter().chain(MORE).any(|command| command.name == name), "{name}");
        }
        press(&mut app, KeyCode::BackTab);
        assert!(line(&mut app, 120).ends_with("Press Esc to come back here, then /copy your code"));
        press(&mut app, KeyCode::BackTab);
        assert!(line(&mut app, 120).contains("/copy right   /home start screen"));
        press(&mut app, KeyCode::Esc);
        press(&mut app, KeyCode::Char('a'));
        assert!(!line(&mut app, 120).contains("/home"));
    }

    #[test]
    fn the_first_time_pages_are_shown_once() {
        let folder = folder("welcome");
        let file = folder.join("riscvsim").join("tui-settings");
        let start = |named: bool| {
            let s = &SAMPLES[0];
            let path = named.then(|| folder.join("a.s"));
            let mut app = App::new(path, s.source.into(), s.file.into(), false, Arc::new(Mutex::new(None)), crate::doctor::InstallMethod::Manual);
            app.prefs = prefs::load(&file);
            app.prefs_path = Some(file.clone());
            app.boot();
            app
        };
        // Never with a file. Without one: the first time.
        assert!(start(true).intro.is_none());
        let mut app = start(false);
        press(&mut app, KeyCode::Down);
        press(&mut app, KeyCode::Down);
        assert!(app.intro.is_some() && !file.exists(), "looking at a color saves nothing");
        press(&mut app, KeyCode::Enter);
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "theme=light\nmotion=on\nmouse=off\n");
        press(&mut app, KeyCode::Enter);
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "theme=light\nmotion=on\nmouse=off\nwelcome=seen\n");
        assert_eq!(app.popup(), Some(Popup::Start));
        assert!(start(false).intro.is_none());
        // Settings from earlier versions see them once, and stay.
        for (old, new) in [("theme=dark\nmotion=off\n", "theme=dark\nmotion=off\nmouse=off\nwelcome=seen\n"), ("mouse=on\n", "theme=auto\nmotion=on\nmouse=on\nwelcome=seen\n")] {
            for skip in ["escape", "slash", "quit"] {
                std::fs::write(&file, old).unwrap();
                let mut app = start(false);
                assert!(app.intro.is_some());
                match skip {
                    "escape" => press(&mut app, KeyCode::Esc),
                    "slash" => {
                        key(&mut app, '/');
                        let screen = render(&mut app, 80, 24);
                        assert!(screen.contains(" Commands ") && app.gate == Gate::Welcome, "{screen}");
                    }
                    _ => {
                        ctrl(&mut app, 'c');
                        assert!(app.quit);
                    }
                }
                assert_eq!(std::fs::read_to_string(&file).unwrap(), new);
                assert!(app.intro.is_none() && start(false).intro.is_none());
            }
        }
        // A file that cannot be written is no reason to say anything.
        std::fs::remove_dir_all(folder.join("riscvsim")).unwrap();
        std::fs::write(folder.join("riscvsim"), "in the way").unwrap();
        let mut app = start(false);
        press(&mut app, KeyCode::Enter);
        press(&mut app, KeyCode::Enter);
        assert!(app.intro.is_none() && app.notice.is_none() && app.popup() == Some(Popup::Start));
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn typed_instructions_add_up() {
        // From the first screen they start a program of their own.
        let mut app = sample_app(true);
        for line in ["addi t0, zero, 5", "addi t1, zero, 20", "add t2, t0, t1"] {
            type_line(&mut app, line);
        }
        assert_eq!((app.file_name.as_str(), register(&app, 7)), ("scratch.s", 25));
        assert_eq!(app.source, "addi t0, zero, 5\naddi t1, zero, 20\nadd t2, t0, t1\n");
        // With a program open they go on from its registers.
        let mut app = ready_app();
        app.finish();
        type_line(&mut app, "addi t2, t2, 100");
        assert!(app.source.starts_with(SAMPLES[0].source) && register(&app, 7) == 113, "{}", app.source);
        press(&mut app, KeyCode::Enter);
        assert!(app.source.ends_with("addi t2, t2, 100\n"), "starting over keeps it");
        type_line(&mut app, "/undo");
        assert_eq!(app.source, SAMPLES[0].source);
        // Data at the end of a program, and one that never ends.
        let mut app = program(Lang::Asm, "data.s", ".text\nla t0, x\nlw t1, 0(t0)\n.data\nx: .word 7\n");
        type_line(&mut app, "addi t1, t1, 1");
        assert_eq!(register(&app, 6), 8);
        let mut app = program(Lang::Asm, "loop.s", "loop:\nj loop\n");
        type_line(&mut app, "nop");
        assert!(app.notice.as_ref().unwrap().0.contains("It has not come to line 3 yet.") && !app.halted());
    }

    #[test]
    fn typed_instructions_end_with_the_last_register_written() {
        let mut app = sample_app(true);
        for line in ["li a0, 3", "addi t0, zero, 5", "addi t1, zero, 20", "add t2, t0, t1"] {
            type_line(&mut app, line);
        }
        assert!(app.sentence().1.starts_with("t2 is 25."), "{}", app.sentence().1);
        assert!(render(&mut app, 92, 29).contains("t2 is 25."));
        // Still so after a step back and forward, and after starting over.
        press(&mut app, KeyCode::Left);
        press(&mut app, KeyCode::Right);
        assert!(app.sentence().1.starts_with("t2 is 25."));
        app.restart();
        app.finish();
        assert!(app.sentence().1.starts_with("t2 is 25."));
        // A program that was opened is about a0, as before.
        let mut app = program(Lang::Asm, "a.s", "li a0, 3\nli t2, 25\n");
        app.finish();
        assert!(app.sentence().1.starts_with("a0 is 3."));
        type_line(&mut app, "addi t2, t2, 1");
        assert!(app.sentence().1.starts_with("t2 is 26."));
    }

    /// The rows filled to show new text, without the frame around them.
    fn printed_now(app: &mut App) -> Vec<String> {
        let screen = render(app, 92, 29);
        assert!(screen.contains(" Output "), "{screen}");
        match (app.fresh, &app.snap) {
            (Some((from, _)), Some(snap)) => snap.printed[from..].lines().map(str::to_string).collect(),
            _ => Vec::new(),
        }
    }

    #[test]
    fn printing_opens_the_output_tab_and_says_what_is_printed() {
        let mut app = ready_app();
        type_line(&mut app, "/examples hello");
        assert_eq!((app.file_name.as_str(), app.view), ("hello.c", View::Code(Lang::Asm)));
        assert!(!app.views().contains(&View::Output), "nothing is printed yet");
        while app.snap.as_ref().unwrap().printed.is_empty() {
            app.step(1);
        }
        assert_eq!((app.view, printed_now(&mut app)), (View::Output, vec!["Hello!".to_string()]));
        assert!(app.sentence().1.contains("prints \"Hello!\""), "{}", app.sentence().1);
        // The step after it has nothing new.
        app.step(1);
        assert!(app.fresh.is_none() && app.view == View::Output);
        while !app.snap.as_ref().unwrap().printed.ends_with("be 21") {
            app.step(1);
        }
        assert_eq!(app.sentence().1, "This ecall prints 21.");
        while !app.snap.as_ref().unwrap().printed.ends_with(".\n") {
            app.step(1);
        }
        crate::snapshots::check("tui.design.hello-prints.92x29", &render(&mut app, 92, 29));
        app.finish();
        let end = render(&mut app, 92, 29);
        crate::snapshots::check("tui.design.hello-end.92x29", &end);
        let at = |text: &str| end.rfind(text).unwrap_or_else(|| panic!("{text}:\n{end}"));
        assert!(at("It printed:") < at("  Hello!") && at("Next year") < at("instructions ran in"), "{end}");
        assert!(!end.contains("It returned") && !end.contains("The answer is"), "{end}");
        for (width, height) in [(80, 24), (60, 24)] {
            let end = render(&mut app, width, height);
            assert!(end.contains("It printed:") && end.contains("Next year you will be 21."), "{end}");
        }
        // Back to the start: nothing is printed, and the first tab is back.
        while app.can_step_back() {
            app.step_back();
        }
        assert!(cycle(&app) == 0 && app.snap.as_ref().unwrap().printed.is_empty());
        assert_eq!(app.view, View::Code(Lang::Asm));
        assert!(!render(&mut app, 92, 29).contains(" Output "));
    }

    /// Every row of the result, with nothing cut off at its end.
    #[test]
    fn a_result_with_many_printed_lines_shows_all_of_itself() {
        for (count, more) in [(3, None), (4, Some("and 1 more line")), (15, Some("and 12 more lines"))] {
            let source = format!("#include <stdio.h>\nint main() {{\n    for (int i = 1; i <= {count}; i++) printf(\"line %d\\n\", i);\n    return 6;\n}}\n");
            let mut app = program(Lang::C, "lines.c", &source);
            app.finish();
            let end = render(&mut app, 92, 29);
            assert!(end.contains("    line 3 ") && end.contains(more.unwrap_or("It printed:")), "{end}");
            if count == 15 {
                crate::snapshots::check("tui.result.many-lines.92x29", &end);
            }
            for (width, height) in [(92, 29), (120, 40), (80, 24), (60, 24), (60, 20)] {
                let end = render(&mut app, width, height);
                let words = flat(&end);
                for needle in ["It returned 6.", "instructions ran in", "branches wrong.", "Next: /to", "/examples"] {
                    assert!(words.contains(needle), "{width}x{height} {needle}:\n{end}");
                }
                assert!(end.contains("╭─ C ─") && end.contains("╭─ Output ─"), "{end}");
            }
        }
    }

    #[test]
    fn only_the_current_line_wraps_when_it_is_too_long() {
        let long = "    printf(\"one %d two %d three %d four %d five %d\\n\", first, second, first + second, first * second, first - second);";
        let source = format!("#include <stdio.h>\nint main() {{\n    int first = 12;\n    int second = 30;\n{long}\n{long}\n    return 0;\n}}\n");
        let mut app = program(Lang::C, "long.c", &source);
        while app.current_line().map(|(line, _)| line) != Some(5) {
            app.step(1);
        }
        let screen = render(&mut app, 92, 29);
        crate::snapshots::check("tui.c.long-line.92x29", &screen);
        let rows: Vec<&str> = screen.lines().collect();
        let at = rows.iter().position(|l| l.contains("❯  5")).unwrap();
        let left = |row: usize| rows[row].split('│').nth(1).unwrap().trim_end().to_string();
        // Three rows for this one, one row for the next.
        assert!(!left(at).contains('…') && !left(at + 1).contains('…'), "{screen}");
        assert!(left(at + 3).contains("6      printf(") && left(at + 3).ends_with('…'), "{screen}");
        let buf = cells(&mut app, 92, 29);
        for row in 0..3 {
            assert_eq!(buf[(40, (at + row) as u16)].bg, dark(ROW), "row {row}");
        }
        assert_ne!(buf[(40, (at + 3) as u16)].bg, dark(ROW));
        // A line that fits in three rows is there to its end.
        let short = "    printf(\"one %d two %d three %d\\n\", first, second, first + second);";
        let mut app = program(Lang::C, "long.c", &source.replace(long, short));
        while app.current_line().map(|(line, _)| line) != Some(5) {
            app.step(1);
        }
        let screen = render(&mut app, 92, 29);
        let left: String = screen.lines().filter_map(|l| l.split('│').nth(1)).collect();
        assert!(flat(&left).contains("first + second); 6"), "{screen}");
        // A click on the row after it goes to the next line.
        let rows: Vec<&str> = screen.lines().collect();
        let row = rows.iter().position(|l| l.contains("6      printf(")).unwrap() as u16;
        let click = |kind| MouseEvent { kind, column: 20, row, modifiers: ratatui::crossterm::event::KeyModifiers::NONE };
        app.on_mouse(click(MouseEventKind::Down(MouseButton::Left)));
        assert_eq!(app.editor.cursor().0, 6);
        // Small windows still show the whole line and never panic.
        for (width, height) in [(60, 20), (60, 24), (80, 24)] {
            let mut app = program(Lang::C, "long.c", &source);
            while app.current_line().map(|(line, _)| line) != Some(6) {
                app.step(1);
            }
            assert!(render(&mut app, width, height).contains("❯  6"));
        }
    }

    #[test]
    fn finish_marks_no_printed_line_as_new() {
        let mut app = ready_app();
        type_line(&mut app, "/examples hello");
        while app.snap.as_ref().unwrap().printed.is_empty() {
            app.step(1);
        }
        assert_eq!(printed_now(&mut app), ["Hello!"]);
        type_line(&mut app, "/finish");
        assert_eq!((app.view, printed_now(&mut app)), (View::Output, Vec::new()));
        let screen = render(&mut app, 92, 29);
        let row = screen.lines().position(|l| l.contains("Next year you will be 21.   ")).unwrap() as u16;
        let buf = cells(&mut app, 92, 29);
        assert!((50..90).all(|x| buf[(x, row)].bg != dark(ROW)), "{screen}");
    }

    #[test]
    fn output_leaves_a_picked_tab_alone_and_copies() {
        let mut app = ready_app();
        type_line(&mut app, "/examples hello");
        type_line(&mut app, "/registers");
        app.finish();
        assert_eq!(app.view, View::Registers, "the user picked it");
        assert!(app.views().contains(&View::Output) && render(&mut app, 92, 29).contains(" Output "));
        while app.view != View::Output {
            press(&mut app, KeyCode::Tab);
        }
        assert!(render(&mut app, 92, 29).contains("Hello!"));
        // Another program starts over.
        let mut app = program(Lang::C, "six.c", "#include <stdio.h>\nint main() {\n    for (int i = 1; i < 6; i++) printf(\"%d\\n\", i);\n    return 6;\n}\n");
        app.finish();
        let end = render(&mut app, 92, 29);
        assert_eq!(app.view, View::Output);
        assert!(end.contains("and 2 more lines") && end.contains("It returned 6."), "{end}");
        // Control characters never reach the terminal.
        let mut app = program(Lang::Asm, "bell.s", "li a0, 27\nli a7, 11\necall\nli a0, 7\necall\n");
        app.finish();
        assert!(render(&mut app, 92, 29).contains("??"));
    }

    #[test]
    fn pasted_text_in_no_known_language_asks_which_one_it_is() {
        const PYTHON: &str = "def add(a, b):\n    return a + b\n\nprint(add(1, 2))";
        // On the first screen, over a program, and over the starter.
        for at in 0..3 {
            let mut app = if at == 0 { sample_app(true) } else { ready_app() };
            if at == 2 {
                type_line(&mut app, "/new c");
            }
            let before = app.source.clone();
            app.on_paste(PYTHON);
            assert_eq!((app.popup(), app.source.as_str()), (Some(Popup::Language), before.as_str()), "{at}");
            let screen = render(&mut app, 92, 29);
            if at == 1 {
                crate::snapshots::check("tui.design.which-language.92x29", &screen);
            }
            for name in ["Which language is this?", "❯ C", "C++", "Rust", "RISC-V", "does not look like any of these four"] {
                assert!(screen.contains(name), "{name}:\n{screen}");
            }
            press(&mut app, KeyCode::Esc);
            assert_eq!((app.popup() == Some(Popup::Language), app.source.as_str()), (false, before.as_str()), "Esc opens nothing");
            app.on_paste(PYTHON);
            press(&mut app, KeyCode::Down);
            press(&mut app, KeyCode::Down);
            press(&mut app, KeyCode::Enter);
            assert_eq!((app.lang, app.source.as_str(), app.file_name.as_str()), (Lang::Rust, &*format!("{PYTHON}\n"), "pasted.rs"));
            assert!(app.notice.as_ref().unwrap().0.starts_with("This opened as Rust."), "{:?}", app.notice);
        }
    }

    #[test]
    fn control_u_and_control_w_edit_the_input_line() {
        let mut app = ready_app();
        for c in "add t2, t0,  t1".chars() {
            key(&mut app, c);
        }
        for left in ["add t2, t0,  ", "add t2, ", "add ", "", ""] {
            ctrl(&mut app, 'w');
            assert_eq!(app.command_input, left);
        }
        for c in "/new c".chars() {
            key(&mut app, c);
        }
        ctrl(&mut app, 'u');
        assert!(app.command_input.is_empty() && app.suggestions().is_empty());
        // The program being written is not the input line.
        type_line(&mut app, "/new c");
        let text = app.editor.text();
        ctrl(&mut app, 'u');
        ctrl(&mut app, 'w');
        assert_eq!(app.editor.text(), text);
        // A file name is.
        ctrl(&mut app, 's');
        ctrl(&mut app, 'u');
        assert!(app.naming && app.command_input.is_empty());
    }

    #[test]
    fn copy_takes_the_program_or_the_open_view() {
        let mut app = program(Lang::C, "gcd.c", GCD_C);
        type_line(&mut app, "/copy");
        assert_eq!((app.copied.as_str(), app.notice.as_ref().unwrap().0.as_str()), (GCD_C, "Copied 10 lines."));
        type_line(&mut app, "/copy right");
        assert_eq!(app.copied, app.built.asm);
        type_line(&mut app, "/to rust");
        type_line(&mut app, "/copy right");
        assert!(app.copied.contains("std::process::exit(answer());"), "{}", app.copied);
        app.finish();
        type_line(&mut app, "/registers");
        type_line(&mut app, "/copy right");
        assert!(app.copied.lines().count() == 32 && app.copied.contains("a0          6\n"), "{}", app.copied);
        type_line(&mut app, "/memory");
        render(&mut app, 92, 29);
        type_line(&mut app, "/copy right");
        assert!(app.copied.starts_with("0x7f"), "{}", app.copied);
        type_line(&mut app, "/log");
        type_line(&mut app, "/copy right");
        assert!(app.copied.contains("gcd.c"));
        type_line(&mut app, "/copy up");
        assert_eq!(app.notice.as_ref().unwrap().1, "err");
        let mut app = program(Lang::Asm, "one.s", "nop\n");
        type_line(&mut app, "/copy");
        assert_eq!(app.notice.as_ref().unwrap().0, "Copied 1 line.");
    }

    #[test]
    fn the_mouse_can_be_given_back() {
        let mut app = ready_app();
        assert!(!app.prefs.mouse, "the mouse selects text until clicks are asked for");
        type_line(&mut app, "/mouse on");
        let said = "You can click here now. Hold Shift, Option or Fn to select text, depending on your terminal.";
        assert!(app.prefs.mouse && app.notice.as_ref().unwrap().0 == said);
        key(&mut app, '?');
        assert!(render(&mut app, 80, 24).contains("Hold Shift, Option or Fn to select text, or type /copy."));
        press(&mut app, KeyCode::Esc);
        type_line(&mut app, "/mouse off");
        assert!(!app.prefs.mouse && app.notice.as_ref().unwrap().0 == "The mouse selects text again.");
        type_line(&mut app, "/mouse");
        assert!(render(&mut app, 92, 29).contains("They are off now."));
        press(&mut app, KeyCode::Enter);
        assert!(app.prefs.mouse);
    }

    #[test]
    fn a_typed_mistake_stays_to_be_fixed() {
        let mut app = ready_app();
        let source = app.source.clone();
        type_line(&mut app, "adi t0, t0, 1");
        assert_eq!(app.notice.as_ref().unwrap().0, "adi is not an instruction. Did you mean addi?");
        assert_eq!((app.command_input.as_str(), app.source.as_str()), ("adi t0, t0, 1", source.as_str()));
        assert!(render(&mut app, 92, 29).contains("adi is not an instruction. Did you mean addi?"));
        type_line(&mut app, "def t0, t0, 1");
        assert_eq!(app.notice.as_ref().unwrap().0, "def is not an instruction.");
        type_line(&mut app, "finish");
        assert!(app.notice.as_ref().unwrap().0.ends_with("Did you mean /finish?"));
        press(&mut app, KeyCode::Esc);
        assert!(app.command_input.is_empty() && app.notice.is_none());
    }

    #[test]
    fn an_instruction_leaves_a_c_program_alone() {
        for lang in [Lang::C, Lang::Cpp, Lang::Rust] {
            let source = if lang == Lang::Rust { RUST } else { GCD_C };
            let mut app = program(lang, "mine", source);
            app.step(20);
            type_line(&mut app, "addi t0, zero, 5");
            assert_eq!((app.lang, app.source.as_str(), cycle(&app)), (lang, source, 20));
            assert!(app.notice.as_ref().unwrap().0.contains("/new asm"));
        }
    }

    #[test]
    fn saving_asks_for_a_name_and_never_writes_over_another_file() {
        let folder = folder("save");
        std::fs::write(folder.join("taken.c"), "mine").unwrap();
        let mut app = ready_app();
        app.working_dir = folder.display().to_string();
        type_line(&mut app, "/new c");
        write(&mut app, " ");
        ctrl(&mut app, 's');
        assert!(app.naming && app.command_input == "program.c");
        let asking = render(&mut app, 92, 29);
        assert!(asking.contains("a name for the file") && asking.contains("  Enter save   Esc cancel"), "{asking}");
        type_line(&mut app, "taken");
        assert_eq!(app.popup(), Some(Popup::Replace));
        press(&mut app, KeyCode::Enter);
        assert!(app.naming, "the first choice is another name");
        type_line(&mut app, "x.rs");
        assert!(app.naming && app.notice.as_ref().unwrap().0.contains("ends in .c"));
        type_line(&mut app, "fine");
        assert!(!app.naming && app.writing && !app.unsaved() && app.file_name == "fine.c");
        assert_eq!(std::fs::read_to_string(folder.join("fine.c")).unwrap(), app.source);
        assert_eq!(std::fs::read_to_string(folder.join("taken.c")).unwrap(), "mine");
        // The next save needs no name, unless the file changed meanwhile.
        write(&mut app, " ");
        ctrl(&mut app, 's');
        assert!(!app.unsaved() && !app.naming);
        std::fs::write(folder.join("fine.c"), "changed elsewhere").unwrap();
        write(&mut app, " ");
        ctrl(&mut app, 's');
        assert_eq!(app.popup(), Some(Popup::Replace));
        press(&mut app, KeyCode::Down);
        press(&mut app, KeyCode::Enter);
        assert_eq!(std::fs::read_to_string(folder.join("fine.c")).unwrap(), app.source);
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn leaving_with_unsaved_work_asks_first() {
        let folder = folder("leave");
        let changed = || {
            let mut app = program(Lang::C, "gcd.c", GCD_C);
            app.working_dir = folder.display().to_string();
            type_line(&mut app, "/edit 1");
            write(&mut app, " ");
            app
        };
        let mut app = changed();
        ctrl(&mut app, 'c');
        let screen = render(&mut app, 92, 29);
        crate::snapshots::check("tui.design.save.92x29", &screen);
        assert!(!app.quit && screen.contains("╭─ Save gcd.c before you leave? ─") && !screen.contains("editing"), "{screen}");
        press(&mut app, KeyCode::Down);
        press(&mut app, KeyCode::Down);
        press(&mut app, KeyCode::Enter);
        assert!(!app.quit && app.writing && app.popup().is_none(), "keep writing");
        // Also when the writing was over, and with the cursor where it was.
        app.editor.go_to(4, 3);
        let at = app.editor.cursor();
        press(&mut app, KeyCode::Esc);
        assert!(!app.writing);
        app.step(6);
        type_line(&mut app, "/quit");
        press(&mut app, KeyCode::Down);
        press(&mut app, KeyCode::Down);
        press(&mut app, KeyCode::Enter);
        assert_eq!((app.quit, app.writing, app.editor.cursor()), (false, true, at));
        ctrl(&mut app, 'c');
        press(&mut app, KeyCode::Enter);
        assert!(app.naming && !app.quit);
        press(&mut app, KeyCode::Enter);
        assert!(app.quit && folder.join("gcd.c").exists());
        // Every way to another program asks too, and then goes there.
        for line in ["/quit", "/examples factorial", "/new rust", "/demo 2", "/tour", "/serve", "/open nowhere.c"] {
            let mut app = changed();
            press(&mut app, KeyCode::Esc);
            let source = app.source.clone();
            type_line(&mut app, line);
            assert_eq!((app.popup(), app.source.as_str(), app.quit), (Some(Popup::Save), source.as_str(), false), "{line}");
            press(&mut app, KeyCode::Down);
            press(&mut app, KeyCode::Enter);
            assert!(app.quit || app.source != source || line.starts_with("/open"), "{line}");
        }
        let mut app = changed();
        ctrl(&mut app, 'c');
        ctrl(&mut app, 'c');
        assert!(app.quit, "pressed twice, it leaves");
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn unsaved_work_survives_closing_the_app() {
        let folder = folder("copy");
        let copy = folder.join("riscvsim").join("unsaved-work");
        let start = || {
            let s = &SAMPLES[0];
            let mut app =
                App::new(None, s.source.into(), s.file.into(), false, Arc::new(Mutex::new(None)), crate::doctor::InstallMethod::Manual);
            app.copy_path = Some(copy.clone());
            app.working_dir = folder.display().to_string();
            app.boot();
            app
        };
        let mut app = start();
        assert_eq!(app.popup(), Some(Popup::Start), "nothing to offer yet");
        type_line(&mut app, "/new c");
        app.on_paste(GCD_C);
        write(&mut app, "// more");
        let source = app.source.clone();
        // Closed without a word: the copy is written on its own.
        std::thread::sleep(std::time::Duration::from_millis(3050));
        app.tick();
        drop(app);
        for fresh in [true, false] {
            let mut app = start();
            assert_eq!(app.popup(), Some(Popup::Unsaved));
            let screen = render(&mut app, 80, 24);
            assert!(screen.contains("Open your unsaved work?") && screen.contains("❯ Open it") && screen.contains("Start fresh"), "{screen}");
            if fresh {
                press(&mut app, KeyCode::Down);
            }
            press(&mut app, KeyCode::Enter);
            if fresh {
                assert!(app.popup() == Some(Popup::Start) && copy.exists());
                continue;
            }
            assert_eq!((app.lang, app.source.as_str(), app.unsaved()), (Lang::C, source.as_str(), true));
            ctrl(&mut app, 's');
            type_line(&mut app, "kept.c");
            assert!(!copy.exists(), "saved, so the copy is not needed");
        }
        assert_eq!(std::fs::read_to_string(folder.join("kept.c")).unwrap(), source);
        assert_eq!(start().popup(), Some(Popup::Start));
        // A file named at the start opens without a question.
        let last = prefs::Unsaved { name: "old.c".into(), lang: Lang::C, xlen: 32, file: None, source: GCD_C.into() };
        prefs::keep_copy(&copy, &last).unwrap();
        let file = folder.join("sum.c");
        std::fs::write(&file, SUM).unwrap();
        let named = || {
            let mut app =
                App::new(Some(file.clone()), SUM.into(), "sum.c".into(), false, Arc::new(Mutex::new(None)), crate::doctor::InstallMethod::Manual);
            app.copy_path = Some(copy.clone());
            app.boot();
            app
        };
        let mut app = named();
        assert_eq!((app.popup(), app.source.as_str()), (None, SUM));
        assert!(app.notice.as_ref().unwrap().0.ends_with("You also have unsaved work. Type /unsaved to open it."), "{:?}", app.notice);
        type_line(&mut app, "/unsaved");
        assert_eq!((app.lang, app.source.as_str(), app.file_name.as_str(), app.unsaved()), (Lang::C, GCD_C, "old.c", true));
        // Saving other work does not take the waiting work away.
        prefs::keep_copy(&copy, &last).unwrap();
        let mut app = named();
        type_line(&mut app, "/edit 1");
        write(&mut app, " ");
        ctrl(&mut app, 's');
        assert!(!app.unsaved() && prefs::read_copy(&copy) == Some(last));
        std::fs::remove_file(&copy).unwrap();
        type_line(&mut app, "/examples factorial");
        press(&mut app, KeyCode::Esc);
        let mut app = ready_app();
        type_line(&mut app, "/unsaved");
        assert_eq!(app.notice.as_ref().unwrap().0, "There is no other unsaved work.");
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn the_menu_finds_commands_by_name_and_by_what_they_do() {
        let find = |typed: &str| crate::tui::commands::matching(typed).iter().map(|c| c.name).collect::<Vec<_>>();
        assert_eq!(find("").len(), 10);
        assert_eq!(find("fast"), ["speed"]);
        assert_eq!(find("answer"), ["finish"]);
        assert_eq!(find("re")[0], "restart");
        assert_eq!(find("o")[0], "open");
        for name in ["back", "theme", "edit", "quit", "save"] {
            assert!(find(name).is_empty(), "Enter runs /{name} itself");
        }
        let mut app = ready_app();
        for (line, popup) in [("/to", Popup::To), ("/speed", Popup::Speed), ("/new", Popup::New), ("/open", Popup::Files), ("/motion", Popup::Motion), ("/language", Popup::Language), ("/theme", Popup::Theme)] {
            type_line(&mut app, line);
            assert_eq!(app.popup(), Some(popup), "{line}");
            press(&mut app, KeyCode::Esc);
        }
    }

    #[test]
    fn the_result_suggests_a_language_that_is_not_open() {
        let mut app = program(Lang::C, "gcd.c", GCD_C);
        app.finish();
        assert!(render(&mut app, 92, 29).contains("/to cpp to see it in C++"));
        type_line(&mut app, "/to cpp");
        let screen = render(&mut app, 92, 29);
        assert!(screen.contains("/to rust to see it in Rust") && !screen.contains("/to cpp"), "{screen}");
        type_line(&mut app, "/to rust");
        let screen = render(&mut app, 92, 29);
        assert!(screen.contains("Next: /examples for another program") && !screen.contains("/to "), "{screen}");
    }

    #[test]
    fn loads_and_stores_name_their_variable_in_c() {
        let mut app = program(Lang::C, "sum.c", SUM);
        let mut said = Vec::new();
        while !app.halted() {
            app.step(1);
            said.push(app.sentence().1);
        }
        let has = |text: &str| said.iter().any(|s| s.starts_with(text));
        assert!(has("lw is getting the address of i, so it can read it next."), "{said:?}");
        assert!(has("sw is getting the address of sum, so it can write it next."), "{said:?}");
        // A program in RISC-V keeps the address.
        let mut app = ready_app();
        app.load_sample(1);
        let mut said = String::new();
        while !app.halted() {
            app.step(1);
            said += &app.sentence().1;
        }
        assert!(said.contains("works out the address to read: 0x10000000."), "{said}");
    }

    /// An app on the RV64 sample, as `riscvsim tui --xlen=64` starts it.
    fn rv64_app(color: bool) -> App {
        let s = &crate::tui::samples::RV64_SAMPLE;
        let mut app = App::new(
            None,
            s.source.into(),
            s.file.into(),
            false,
            Arc::new(Mutex::new(None)),
            crate::doctor::InstallMethod::Manual,
        );
        app.caps = Caps { color, unicode: true };
        app.xlen = 64;
        app.boot();
        app.dismiss_welcome();
        app
    }

    #[test]
    fn rv64_screens_at_80x24_and_120x40() {
        for color in [true, false] {
            let tag = if color { "color" } else { "nocolor" };
            for (w, h) in [(80u16, 24u16), (120, 40)] {
                let mut app = rv64_app(color);
                assert!(app.log.iter().any(|l| l.text.contains("wide-values.s")));
                // cycle 6: addi x2 writes back, addw is in EX
                app.step(6);
                let pipe = render(&mut app, w, h);
                assert!(pipe.contains("addw"), "{pipe}");
                crate::snapshots::check(&format!("tui.rv64.pipeline.{tag}.{w}x{h}"), &pipe);
                // run to the end, then the registers in both number styles
                app.step(20);
                let regs = render(&mut app, w, h);
                assert!(regs.contains("0x0000_0100_0000_0005"), "{regs}");
                // Even at 80x24 the full RV64 result must be readable.
                assert!(regs.contains("x10   0 → -1"), "{regs}");
                crate::snapshots::check(&format!("tui.rv64.registers.{tag}.{w}x{h}"), &regs);
                type_line(&mut app, "/hex");
                let hex = render(&mut app, w, h);
                assert!(hex.contains("x10   → 0xffff_ffff_ffff_ffff") || hex.contains("x10   0x0000_0000_0000_0000 → 0xffff_ffff_ffff_ffff"), "{hex}");
                crate::snapshots::check(&format!("tui.rv64.registers-hex.{tag}.{w}x{h}"), &hex);
                for line in pipe.lines().chain(regs.lines()).chain(hex.lines()) {
                    assert!(text_width(&line) <= w as usize, "{line}");
                }
            }
        }
    }

    #[test]
    fn rv32_screens_at_80x24_and_120x40() {
        for (w, h) in [(80u16, 24u16), (120, 40)] {
            let mut app = ready_app();
            app.step(4);
            crate::snapshots::check(&format!("tui.rv32.pipeline.{w}x{h}"), &render(&mut app, w, h));
            press(&mut app, KeyCode::Tab);
            crate::snapshots::check(&format!("tui.rv32.memory.{w}x{h}"), &render(&mut app, w, h));
        }
    }

    /// An app on `sample`, stepped until `want` holds (or the program ends).
    fn app_at(sample: &crate::tui::samples::Sample, caps: Caps, want: impl Fn(&crate::machine::Snap) -> bool) -> App {
        let mut app = App::new(
            None,
            sample.source.into(),
            sample.file.into(),
            false,
            Arc::new(Mutex::new(None)),
            crate::doctor::InstallMethod::Manual,
        );
        app.caps = caps;
        app.xlen = sample.xlen;
        app.boot();
        app.dismiss_welcome();
        while !app.halted() && !app.snap.as_ref().is_some_and(&want) {
            app.step(1);
        }
        assert!(app.snap.as_ref().is_some_and(&want), "{} never reached the wanted cycle", sample.file);
        app
    }

    #[test]
    fn adaptive_layout_snapshots() {
        use crate::tui::samples::{RV64_SAMPLE, SAMPLES};
        let busy = |s: &crate::machine::Snap| s.stages.iter().all(|st| st.state == StageState::Normal);
        let stall = |s: &crate::machine::Snap| explain::waiting(s);
        let flush = |s: &crate::machine::Snap| !s.view.flushed.is_empty();
        let rv64 = |s: &crate::machine::Snap| s.stages.iter().any(|st| st.state == StageState::Normal && st.name == "EX" && st.text.as_deref().is_some_and(|t| t.starts_with("addw")));
        let color = Caps { color: true, unicode: true };
        let plain = Caps { color: false, unicode: false };
        type Want<'a> = &'a dyn Fn(&crate::machine::Snap) -> bool;
        let cases: Vec<(&str, &crate::tui::samples::Sample, Want, Caps)> = vec![
            ("busy", &SAMPLES[3], &busy, color),
            ("busy.ascii-nocolor", &SAMPLES[3], &busy, plain),
            ("stall", &SAMPLES[1], &stall, color),
            ("flush", &SAMPLES[2], &flush, color),
            ("rv64", &RV64_SAMPLE, &rv64, color),
        ];
        for (name, sample, want, caps) in cases {
            for (w, h) in [(60u16, 24u16), (80, 24), (92, 29), (100, 30), (120, 40), (160, 40)] {
                let mut app = app_at(sample, caps, want);
                let text = render(&mut app, w, h);
                for line in text.lines() {
                    assert!(text_width(&line) <= w as usize, "{name} {w}: {line}");
                }
                // Full stage names, and nothing cut off: the footer and the
                // sentence are whole at every size.
                for (_, label) in STAGES {
                    assert!(text.contains(label), "{name} {w}: {label}\n{text}");
                }
                assert!(text.contains("/ commands"), "{name} {w}:\n{text}");
                assert!(flat(&text).contains(&app.sentence().1), "{name} {w}: the whole sentence\n{text}");
                assert!(!text.contains("needs a bigger window"), "{name} {w}x{h}:\n{text}");
                if !caps.unicode {
                    assert!(text.is_ascii(), "{name} {w}:\n{text}");
                }
                // every busy stage names its instruction's mnemonic in full
                let snap = app.snap.as_ref().unwrap();
                for st in snap.stages.iter().filter(|st| st.state == StageState::Normal) {
                    let m = crate::explain::mnemonic(st.text.as_deref().unwrap_or(""));
                    assert!(text.contains(m), "{name} {w}: {m} missing\n{text}");
                }
                assert_eq!(text.contains("dropped"), name == "flush", "{name} {w}:\n{text}");
                crate::snapshots::check(&format!("tui.layout.{name}.{w}x{h}"), &text);
            }
        }
    }

    /// The logo makes one pass at launch. A frame reads the time only from
    /// `app.clock`, which unit tests freeze, so a slow machine draws the
    /// same frame as a fast one, and nothing moves once the pass is over.
    #[test]
    fn frames_read_time_only_from_the_app_clock() {
        let mut app = sample_app(true);
        let Clock::Frozen(start) = app.clock else { panic!("unit tests run on a frozen clock") };
        let first = mark_colors(&mut app);
        assert_eq!(first[0], dark(GREEN));
        std::thread::sleep(std::time::Duration::from_millis(200));
        assert_eq!(mark_colors(&mut app), first, "real time passing changes nothing");
        app.clock = Clock::Frozen(start + std::time::Duration::from_millis(200));
        assert_eq!(mark_colors(&mut app)[1], dark(GREEN));
        assert!(app.launching());
        for ms in [600, 60_000] {
            app.clock = Clock::Frozen(start + std::time::Duration::from_millis(ms));
            assert_eq!(mark_colors(&mut app)[3], dark(GREEN));
            assert!(!app.launching(), "nothing is left to animate");
        }
        app.dismiss_welcome();
        app.step(3);
        assert!(!app.launching());
        assert_eq!(app.tick_timeout().as_millis(), 250);
    }

    #[test]
    fn below_the_minimum_explains_itself() {
        let mut app = ready_app();
        let text = render(&mut app, 59, 24);
        assert!(text.contains("needs a bigger window") && text.contains("59x24") && text.contains("60x20"), "{text}");
        crate::snapshots::check("tui.too-small.59x24", &text);
    }

    /// Every screen still fits at the narrowest supported width.
    #[test]
    fn narrow_screens_at_60_columns() {
        let (w, h) = (60u16, 24u16);
        let mut shots: Vec<(String, String)> = Vec::new();
        let mut app = ready_app();
        key(&mut app, '?');
        shots.push(("help".into(), render(&mut app, w, h)));
        press(&mut app, KeyCode::Esc);
        key(&mut app, '/');
        shots.push(("commands".into(), render(&mut app, w, h)));
        press(&mut app, KeyCode::Esc);
        app.step(5);
        shots.push(("registers".into(), render(&mut app, w, h)));
        press(&mut app, KeyCode::Tab);
        shots.push(("memory".into(), render(&mut app, w, h)));
        let mut wide = rv64_app(true);
        wide.step(20);
        shots.push(("registers.rv64".into(), render(&mut wide, w, h)));
        for (name, text) in shots {
            for line in text.lines() {
                assert!(text_width(&line) <= w as usize, "{name}: {line}");
            }
            crate::snapshots::check(&format!("tui.narrow.{name}.{w}x{h}"), &text);
        }
    }

    /// A full redraw stays far under the 50 ms "instant" bound at every
    /// layout width (run with --nocapture to see the numbers).
    #[test]
    fn redraw_is_instant_at_every_width() {
        let busy = |s: &crate::machine::Snap| s.stages.iter().all(|st| st.state == StageState::Normal);
        for (w, h) in [(60u16, 24u16), (80, 24), (100, 30), (120, 40), (160, 40)] {
            let mut app = app_at(&SAMPLES[3], Caps { color: true, unicode: true }, busy);
            // A fresh terminal each frame, so this is an upper bound.
            let start = std::time::Instant::now();
            let frames = 200;
            for _ in 0..frames {
                render(&mut app, w, h);
            }
            let per = start.elapsed().as_secs_f64() * 1000.0 / frames as f64;
            println!("redraw {w}x{h}: {per:.3} ms per frame");
            assert!(per < 50.0, "{w}x{h}: {per:.1} ms per frame");
        }
    }
}
