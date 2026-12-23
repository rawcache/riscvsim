//! The moving picture at the top of the README, `assets/terminal.svg`.
//!
//! It is made from the frames the app really draws, with their colors: the
//! first example from cycle 0 to the end. The test fails when the file is
//! not what the app draws today; `UPDATE_SNAPSHOTS=1` writes it again.

use super::app::{App, Caps};
use super::draw::draw;
use ratatui::backend::TestBackend;
use ratatui::buffer::{Buffer, Cell};
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::style::{Color, Modifier};
use ratatui::Terminal;
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

const COLUMNS: u16 = 92;
const ROWS: u16 = 26;
/// The picture's width, and the room around the frame.
const WIDTH: f64 = 760.0;
const EDGE: f64 = 14.0;
const ROW: f64 = 15.5;
const COLUMN: f64 = (WIDTH - 2.0 * EDGE) / COLUMNS as f64;
/// The terminal's own two colors.
const BACKGROUND: &str = "#141414";
const TEXT: &str = "#e6e8eb";
/// Seconds each frame stays. The last one stays twice as long.
const STAY: f64 = 1.3;
/// The frame to show when nothing should move.
const STILL: usize = 5;
const TITLE: &str = "riscvsim stepping through a three-line program: the current line, the registers and the five pipeline stages change each cycle.";

/// Open the first example from the start screen, and press Enter to the end.
fn frames() -> Vec<Buffer> {
    let first = &super::samples::SAMPLES[0];
    let mut app = App::new(None, first.source.into(), first.file.into(), false, Arc::new(Mutex::new(None)), crate::doctor::InstallMethod::Manual);
    app.caps = Caps { color: true, unicode: true };
    app.working_dir = "projects/riscv".into();
    app.boot();
    let enter = |app: &mut App| app.on_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    enter(&mut app);
    assert_eq!(app.file_name, "add-forward.s");
    let mut terminal = Terminal::new(TestBackend::new(COLUMNS, ROWS)).unwrap();
    let mut frames = Vec::new();
    loop {
        terminal.draw(|f| draw(f, &mut app)).unwrap();
        frames.push(terminal.backend().buffer().clone());
        if app.halted() {
            return frames;
        }
        enter(&mut app);
    }
}

fn hex(color: Color, normal: &str) -> String {
    match color {
        Color::Reset => normal.to_string(),
        Color::Rgb(r, g, b) => format!("#{r:02x}{g:02x}{b:02x}"),
        other => panic!("a frame in full color has {other:?}"),
    }
}

/// What a cell looks like: (letters, behind them).
fn colors(cell: &Cell) -> (String, String) {
    let (front, back) = (hex(cell.fg, TEXT), hex(cell.bg, BACKGROUND));
    if cell.modifier.contains(Modifier::REVERSED) { (back, front) } else { (front, back) }
}

/// A number without needless zeros.
fn short(n: f64) -> String {
    let text = format!("{n:.2}");
    text.trim_end_matches('0').trim_end_matches('.').to_string()
}

fn left(x: u16) -> f64 {
    EDGE + f64::from(x) * COLUMN
}

/// Neighbors in row `y` that `same` puts together: (first, one past the last).
fn runs(buf: &Buffer, y: u16, same: impl Fn(&Cell, &Cell) -> bool) -> Vec<(u16, u16)> {
    let mut out: Vec<(u16, u16)> = Vec::new();
    for x in 0..COLUMNS {
        match out.last_mut() {
            Some((_, end)) if same(&buf[(x - 1, y)], &buf[(x, y)]) => *end = x + 1,
            _ => out.push((x, x + 1)),
        }
    }
    out
}

/// The filled parts of a frame.
fn fills(buf: &Buffer) -> Vec<String> {
    let mut out = Vec::new();
    for y in 0..ROWS {
        for (from, to) in runs(buf, y, |a, b| colors(a).1 == colors(b).1) {
            let back = colors(&buf[(from, y)]).1;
            if back != BACKGROUND {
                let (x, top, w) = (short(left(from)), short(EDGE + f64::from(y) * ROW), short(left(to) - left(from)));
                out.push(format!("<rect x=\"{x}\" y=\"{top}\" width=\"{w}\" height=\"{ROW}\" fill=\"{back}\"/>"));
            }
        }
    }
    out
}

/// The text of a frame. Each run starts at its own column and is as wide as
/// its cells, so the grid holds in any font. A symbol another font may have
/// to supply is a run by itself. `styles` collects the classes.
fn texts(buf: &Buffer, styles: &mut Vec<String>) -> Vec<String> {
    let looks = |cell: &Cell| (colors(cell).0, cell.modifier - Modifier::REVERSED);
    let kind = |cell: &Cell| if cell.symbol().is_ascii() { "" } else { cell.symbol() }.to_string();
    let line = |cell: &Cell| matches!(cell.symbol(), "─" | "━");
    let mut out = Vec::new();
    for y in 0..ROWS {
        let together = |a: &Cell, b: &Cell| looks(a) == looks(b) && kind(a) == kind(b) && (a.symbol().is_ascii() || line(a));
        for (from, to) in runs(buf, y, together) {
            let whole: String = (from..to).map(|x| buf[(x, y)].symbol()).collect();
            let text = whole.trim();
            if text.is_empty() {
                continue;
            }
            let from = from + (whole.len() - whole.trim_start().len()) as u16;
            let (color, modifier) = looks(&buf[(from, y)]);
            let mut style = format!("fill:{color}");
            for (has, rule) in [(Modifier::BOLD, ";font-weight:700"), (Modifier::ITALIC, ";font-style:italic"), (Modifier::UNDERLINED, ";text-decoration:underline")] {
                if modifier.contains(has) {
                    style.push_str(rule);
                }
            }
            let class = styles.iter().position(|s| *s == style).unwrap_or_else(|| {
                styles.push(style);
                styles.len() - 1
            });
            let count = text.chars().count();
            let wide = if count > 1 { format!(" textLength=\"{}\"", short(count as f64 * COLUMN)) } else { String::new() };
            let text = text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
            let (x, base) = (short(left(from)), short(EDGE + f64::from(y) * ROW + 11.8));
            out.push(format!("<text class=\"s{class}\" x=\"{x}\" y=\"{base}\"{wide}>{text}</text>"));
        }
    }
    out
}

/// One layer: what every frame has, then what is only in some of them.
fn layer(frames: &[Vec<String>]) -> String {
    let always = |item: &&String| frames.iter().all(|frame| frame.contains(item));
    let mut out: String = frames[0].iter().filter(always).cloned().collect();
    let shared: BTreeSet<&String> = frames[0].iter().filter(always).collect();
    for (at, frame) in frames.iter().enumerate() {
        let own: String = frame.iter().filter(|item| !shared.contains(item)).cloned().collect();
        out.push_str(&format!("\n<g class=\"f f{at}\">{own}</g>"));
    }
    out
}

fn picture(frames: &[Buffer]) -> String {
    let mut styles = Vec::new();
    let backs: Vec<Vec<String>> = frames.iter().map(fills).collect();
    let words: Vec<Vec<String>> = frames.iter().map(|frame| texts(frame, &mut styles)).collect();
    let last = frames.len() - 1;
    let total = STAY * (frames.len() + 1) as f64;
    let share = 100.0 / (frames.len() + 1) as f64;
    // Without animation only the still frame is visible. Each frame starts
    // part of the way through, so nothing waits for its first turn.
    let mut css = String::from(".f{visibility:hidden}");
    css.push_str(&format!(".f{STILL}{{visibility:visible}}"));
    css.push_str("@media (prefers-reduced-motion:no-preference){");
    css.push_str(&format!(".f{{animation:one {}s step-end infinite}}.f{last}{{animation-name:last}}", short(total)));
    for at in 0..frames.len() {
        css.push_str(&format!(".f{at}{{animation-delay:{}s}}", short(at as f64 * STAY - total)));
    }
    css.push('}');
    for (name, end) in [("one", share), ("last", 2.0 * share)] {
        css.push_str(&format!("@keyframes {name}{{0%{{visibility:visible}}{}%,100%{{visibility:hidden}}}}", short(end)));
    }
    for (at, style) in styles.iter().enumerate() {
        css.push_str(&format!(".s{at}{{{style}}}"));
    }
    let height = short(2.0 * EDGE + f64::from(ROWS) * ROW);
    format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{WIDTH}\" height=\"{height}\" viewBox=\"0 0 {WIDTH} {height}\" role=\"img\" aria-labelledby=\"t\">\
         <title id=\"t\">{TITLE}</title>\n<style>{css}</style>\n\
         <rect width=\"{WIDTH}\" height=\"{height}\" rx=\"10\" fill=\"{BACKGROUND}\"/>\n\
         <g shape-rendering=\"crispEdges\">{}</g>\n\
         <g font-family=\"ui-monospace, SFMono-Regular, Menlo, Consolas, 'Liberation Mono', monospace\" font-size=\"13\" xml:space=\"preserve\" style=\"white-space:pre\">{}</g></svg>\n",
        layer(&backs),
        layer(&words),
    )
}

#[test]
fn the_readme_picture_is_what_the_app_draws() {
    let frames = frames();
    let screen = |frame: &Buffer| frame.content().iter().map(Cell::symbol).collect::<String>();
    assert_eq!(frames.len(), 8, "cycles 0 to 7, and cycle 7 is the finished screen");
    assert!(screen(&frames[STILL]).contains("cycle 5 of"));
    assert!(screen(&frames[7]).contains("Done"));
    let svg = picture(&frames);
    assert!(svg.len() < 150_000, "{} bytes", svg.len());
    for never in ["<script", "@import", "@font-face", "url(", "href", "<image", "foreignObject"] {
        assert!(!svg.contains(never), "{never} in the picture");
    }
    assert_eq!(svg.matches("http").count(), 1, "only the SVG namespace");

    let assets = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..").join("assets");
    if !assets.is_dir() {
        eprintln!("note: no assets/ in this checkout; skipping the README picture");
        return;
    }
    let path = assets.join("terminal.svg");
    if std::env::var_os("UPDATE_SNAPSHOTS").is_some() {
        std::fs::write(&path, &svg).unwrap();
    }
    let kept = std::fs::read_to_string(&path).unwrap_or_default();
    assert!(kept == svg, "assets/terminal.svg is not what the app draws; rerun with UPDATE_SNAPSHOTS=1 if intended");
}
