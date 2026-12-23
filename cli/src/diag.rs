//! Compiler-style diagnostics:
//!
//! ```text
//! error: unknown instruction 'adddi'
//!  --> bad.s:2:1
//!   |
//! 2 | adddi x2, x1, 3
//!   | ^^^^^ did you mean 'addi'?
//! ```
//!
//! The engine reports a line number and a plain-English message. This module
//! finds the column (the quoted token in the message, located in the source
//! line), lifts any "did you mean" out of the message to sit under the caret,
//! and adds a suggestion of its own for unknown labels and identifiers.

use crate::term::Paint;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Severity {
    Error,
    /// Rendered in yellow; no engine message produces one yet.
    #[allow(dead_code)]
    Warning,
}

#[derive(Debug, Clone)]
pub struct Diagnostic {
    pub severity: Severity,
    pub file: String,
    /// 1-based; 0 when unknown.
    pub line: usize,
    /// 1-based column of the problem, when known.
    pub col: Option<usize>,
    /// Width of the underline (at least 1).
    pub span: usize,
    pub source_line: Option<String>,
    pub message: String,
    /// "did you mean 'x'?" — shown next to the caret.
    pub suggestion: Option<String>,
    /// Extra guidance, shown as `= help: ...`.
    pub help: Option<String>,
}

impl Diagnostic {
    /// Build a diagnostic from an engine error (line + message) and the
    /// source it refers to.
    pub fn from_engine(file: &str, source: &str, line: usize, message: &str) -> Self {
        let (message, mut suggestion) = split_suggestion(&refine_suggestion(message));
        // The engine's wording is for the browser's RV32/RV64 switch; at a
        // terminal the switch is a flag, named in the help line below.
        let message = message.replace(": switch the simulator to RV64, or use the 32-bit form", "");
        let source_line = if line > 0 {
            source.lines().nth(line - 1).map(|l| l.trim_end_matches('\r').to_string())
        } else {
            None
        };
        let token = quoted_token(&message);
        let (col, span) = match (&source_line, &token) {
            (Some(text), Some(tok)) => match find_token(text, tok) {
                Some(c) => (Some(c + 1), tok.chars().count().max(1)),
                None => (None, 1),
            },
            _ => (None, 1),
        };
        if suggestion.is_none() {
            if let Some(tok) = &token {
                suggestion = suggest_for(&message, tok, source);
            }
        }
        let help = help_for(&message);
        Self {
            severity: Severity::Error,
            file: file.to_string(),
            line,
            col,
            span,
            source_line,
            message,
            suggestion,
            help,
        }
    }

    /// Render for a terminal `width` columns wide.
    pub fn render(&self, p: &Paint, width: usize) -> String {
        let mut out = String::new();
        let label = match self.severity {
            Severity::Error => p.error_bold("error"),
            Severity::Warning => p.warn_bold("warning"),
        };
        out.push_str(&format!("{label}{} {}\n", p.bold(":"), p.bold(&self.message)));

        let location = match (self.line, self.col) {
            (0, _) => self.file.clone(),
            (l, Some(c)) => format!("{}:{l}:{c}", self.file),
            (l, None) => format!("{}:{l}", self.file),
        };
        let num = if self.line > 0 { self.line.to_string() } else { String::new() };
        let pad = " ".repeat(num.len());
        let arrow = p.sym("-->", "-->");
        out.push_str(&format!("{pad}{} {location}\n", p.gutter(arrow)));

        let bar = p.gutter("|");
        if let Some(text) = &self.source_line {
            // Expand tabs so the caret lines up; window very long lines.
            let expanded = text.replace('\t', "    ");
            let col_disp = self.col.map(|c| {
                let before: String = text.chars().take(c - 1).collect();
                before.replace('\t', "    ").chars().count()
            });
            let avail = width.saturating_sub(num.len() + 3).max(20);
            let (shown, offset) = window(&expanded, col_disp.unwrap_or(0), self.span, avail, p);
            out.push_str(&format!("{pad} {bar}\n"));
            out.push_str(&format!("{} {bar} {shown}\n", p.gutter(&num)));
            if let Some(c) = col_disp {
                let lead = " ".repeat(c.saturating_sub(offset));
                let span = self.span.min(avail.saturating_sub(c.saturating_sub(offset)).max(1));
                let carets = "^".repeat(span);
                let mark = match self.severity {
                    Severity::Error => p.error_bold(&carets),
                    Severity::Warning => p.warn_bold(&carets),
                };
                let tail = match &self.suggestion {
                    Some(s) => format!(" {}", p.info_bold(s)),
                    None => String::new(),
                };
                out.push_str(&format!("{pad} {bar} {lead}{mark}{tail}\n"));
            } else if let Some(s) = &self.suggestion {
                out.push_str(&format!("{pad} {bar}\n"));
                out.push_str(&format!("{pad} {} {}: {s}\n", p.gutter("="), p.bold("help")));
            }
        } else if let Some(s) = &self.suggestion {
            out.push_str(&format!("{pad} {} {}: {s}\n", p.gutter("="), p.bold("help")));
        }
        if let Some(h) = &self.help {
            let indent = num.len() + 9; // " = help: "
            let lines = crate::term::wrap(h, width.saturating_sub(indent).max(20));
            for (i, l) in lines.iter().enumerate() {
                if i == 0 {
                    out.push_str(&format!("{pad} {} {}: {l}\n", p.gutter("="), p.bold("help")));
                } else {
                    out.push_str(&format!("{}{l}\n", " ".repeat(indent)));
                }
            }
        }
        out
    }
}

/// Cut `text` to `avail` columns around the highlighted span. Returns the
/// shown text and how many columns were dropped from the left.
fn window(text: &str, col: usize, span: usize, avail: usize, p: &Paint) -> (String, usize) {
    let chars: Vec<char> = text.chars().collect();
    if chars.len() <= avail {
        return (text.to_string(), 0);
    }
    let ell = p.sym("…", "...");
    let ell_w = ell.chars().count();
    let mut start = 0usize;
    if col + span + ell_w > avail {
        start = (col + span + ell_w * 2 + 4).saturating_sub(avail).min(chars.len());
    }
    let mut shown = String::new();
    let mut offset = start;
    let mut budget = avail;
    if start > 0 {
        shown.push_str(ell);
        budget -= ell_w;
        offset = start - ell_w;
    }
    let end = (start + budget).min(chars.len());
    let cut = end < chars.len();
    let end = if cut { end - ell_w } else { end };
    shown.extend(&chars[start..end]);
    if cut {
        shown.push_str(ell);
    }
    (shown, offset)
}

/// Split "msg: did you mean 'x'? (rest)" into ("msg (rest)", "did you mean 'x'?").
pub fn split_suggestion(message: &str) -> (String, Option<String>) {
    let Some(at) = message.find("did you mean") else {
        return (message.to_string(), None);
    };
    let head = message[..at].trim_end().trim_end_matches([':', ',', ';', '—', '-']).trim_end();
    let rest = &message[at..];
    let end = rest.find('?').map(|i| i + 1).unwrap_or(rest.len());
    let suggestion = rest[..end].trim().to_string();
    let tail = rest[end..].trim();
    let mut main = head.to_string();
    if !tail.is_empty() {
        main.push(' ');
        main.push_str(tail);
    }
    (main, Some(suggestion))
}

/// The first 'single-quoted' token in a message.
pub fn quoted_token(message: &str) -> Option<String> {
    let start = message.find('\'')? + 1;
    let len = message[start..].find('\'')?;
    let tok = &message[start..start + len];
    (!tok.is_empty() && !tok.contains(' ')).then(|| tok.to_string())
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '.'
}

/// Char index of `token` in `line`, preferring a whole-word match and
/// ignoring anything after a comment marker.
pub fn find_token(line: &str, token: &str) -> Option<usize> {
    let code_end = ["#", "//"]
        .iter()
        .filter_map(|m| line.find(m))
        .min()
        .unwrap_or(line.len());
    let code = &line[..code_end];
    let mut fallback = None;
    let mut from = 0;
    while let Some(rel) = code[from..].find(token) {
        let at = from + rel;
        let before_ok = code[..at].chars().last().is_none_or(|c| !is_word(c));
        let after_ok = code[at + token.len()..].chars().next().is_none_or(|c| !is_word(c));
        let char_idx = code[..at].chars().count();
        if before_ok && after_ok {
            return Some(char_idx);
        }
        fallback.get_or_insert(char_idx);
        from = at + token.len();
    }
    fallback.or_else(|| line.find(token).map(|b| line[..b].chars().count()))
}

/// Edit distance where swapping two neighbouring letters counts as one
/// edit ("rnu" -> "run"), the most common typing slip.
pub fn edit_distance(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let mut d = vec![vec![0usize; b.len() + 1]; a.len() + 1];
    for (i, row) in d.iter_mut().enumerate() {
        row[0] = i;
    }
    for (j, cell) in d[0].iter_mut().enumerate() {
        *cell = j;
    }
    for i in 1..=a.len() {
        for j in 1..=b.len() {
            let cost = usize::from(a[i - 1] != b[j - 1]);
            d[i][j] = (d[i - 1][j] + 1).min(d[i][j - 1] + 1).min(d[i - 1][j - 1] + cost);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                d[i][j] = d[i][j].min(d[i - 2][j - 2] + 1);
            }
        }
    }
    d[a.len()][b.len()]
}

/// Does `name` have every letter of `typed`, in the same order?
fn keeps_letters(typed: &str, name: &str) -> bool {
    let mut name = name.chars();
    typed.chars().all(|c| name.any(|n| n == c))
}

/// The closest candidate within a length-scaled edit distance. Among equally
/// close ones, a name that only adds letters wins: people leave letters out
/// more often than they type a wrong one. More than one letter away, a name
/// has to have every typed letter in order: `def` is not a slip for `beq`.
pub fn closest<'a>(word: &str, candidates: impl IntoIterator<Item = &'a str>) -> Option<&'a str> {
    let n = word.chars().count();
    if n < 3 {
        return None;
    }
    candidates
        .into_iter()
        .filter(|c| *c != word)
        .map(|c| {
            let (typed, name) = (word.to_lowercase(), c.to_lowercase());
            ((edit_distance(&typed, &name), !keeps_letters(&typed, &name)), c)
        })
        .filter(|((far, wrong), _)| *far <= 1 || (*far == 2 && !*wrong))
        .min_by_key(|(rank, _)| *rank)
        .map(|(_, c)| c)
}

/// The instruction names the engine knows. It keeps its own list to itself.
#[rustfmt::skip]
const INSTRUCTIONS: &[&str] = &[
    "add", "sub", "sll", "slt", "sltu", "xor", "srl", "sra", "or", "and", "mul", "mulh", "mulhsu", "mulhu",
    "div", "divu", "rem", "remu", "addi", "slti", "sltiu", "xori", "ori", "andi", "slli", "srli", "srai",
    "lb", "lh", "lw", "lbu", "lhu", "sb", "sh", "sw", "beq", "bne", "blt", "bge", "bltu", "bgeu", "bgt",
    "ble", "bgtu", "bleu", "lui", "auipc", "jal", "jalr", "ecall", "ebreak", "fence", "fence.i", "nop",
    "mv", "li", "la", "not", "neg", "seqz", "snez", "sltz", "sgtz", "beqz", "bnez", "bltz", "bgez", "blez",
    "bgtz", "j", "jr", "ret", "call", "tail",
];
#[rustfmt::skip]
const RV64_INSTRUCTIONS: &[&str] = &[
    "addw", "subw", "sllw", "srlw", "sraw", "mulw", "divw", "divuw", "remw", "remuw", "addiw", "slliw",
    "srliw", "sraiw", "ld", "lwu", "sd", "negw", "sext.w",
];

/// Is this the name of an instruction, at either width?
pub fn is_instruction(word: &str) -> bool {
    INSTRUCTIONS.contains(&word) || RV64_INSTRUCTIONS.contains(&word)
}

/// The engine suggests one instruction name of several that are equally
/// close. Prefer the one that keeps every typed letter: `adi` is `addi`.
pub fn refine_suggestion(message: &str) -> String {
    let Some(rest) = message.strip_prefix("unknown instruction '") else { return message.to_string() };
    let Some((typed, rest)) = rest.split_once('\'') else { return message.to_string() };
    let Some(given) = rest.split_once("did you mean '").and_then(|(_, r)| r.split_once('\'')).map(|(g, _)| g) else {
        return message.to_string();
    };
    let near = edit_distance(typed, given);
    if keeps_letters(typed, given) {
        return message.to_string();
    }
    let wide: &[&str] = if RV64_INSTRUCTIONS.contains(&given) { RV64_INSTRUCTIONS } else { &[] };
    match INSTRUCTIONS.iter().chain(wide).find(|name| edit_distance(typed, name) == near && keeps_letters(typed, name)) {
        Some(better) => message.replacen(&format!("did you mean '{given}'"), &format!("did you mean '{better}'"), 1),
        None => message.to_string(),
    }
}

/// A mistake in one typed instruction, as sentences: "adi is not an
/// instruction. Did you mean addi?"
pub fn typed_mistake(message: &str) -> String {
    let (what, guess) = split_suggestion(&refine_suggestion(message));
    let what = match what.strip_prefix("unknown instruction '").and_then(|rest| rest.split_once('\'')) {
        Some((name, _)) => format!("{name} is not an instruction"),
        None => match what.strip_prefix("label '").and_then(|rest| rest.split_once("' not found")) {
            Some((name, _)) => format!("There is no label called {name} in this program"),
            None => what.replace(['\u{2014}', '\u{b7}'], ",").replace('\'', "").replace(" operand(s)", " values after it"),
        },
    };
    let sentence = |text: &str| {
        let mut chars = text.chars();
        chars.next().map(|first| first.to_uppercase().chain(chars).collect::<String>()).unwrap_or_default()
    };
    // An instruction's name keeps its small letter.
    let what = if what.contains(" is not an instruction") || what.contains(" expects ") { what } else { sentence(&what) };
    match guess {
        Some(guess) => format!("{what}. {}", sentence(&guess).replace('\'', "")),
        None => format!("{}.", what.trim_end_matches('.')),
    }
}

/// Labels defined in assembly source (`name:` at the start of a line).
fn asm_labels(source: &str) -> Vec<&str> {
    source
        .lines()
        .filter_map(|l| {
            let l = l.trim_start();
            let end = l.find(':')?;
            let name = &l[..end];
            (!name.is_empty() && name.chars().all(|c| c.is_alphanumeric() || c == '_' || c == '.'))
                .then_some(name)
        })
        .collect()
}

/// Identifier-like words in source (for C/C++/Rust "not declared" errors).
fn identifiers(source: &str) -> Vec<&str> {
    let mut out: Vec<&str> = source
        .split(|c: char| !(c.is_alphanumeric() || c == '_'))
        .filter(|w| w.chars().next().is_some_and(|c| c.is_alphabetic() || c == '_'))
        .collect();
    out.sort_unstable();
    out.dedup();
    out
}

fn suggest_for(message: &str, token: &str, source: &str) -> Option<String> {
    let lower = message.to_lowercase();
    let pick = if lower.contains("label") && lower.contains("not found") {
        closest(token, asm_labels(source))
    } else if lower.contains("not declared") || lower.contains("undeclared") || lower.contains("unknown function") || lower.contains("not defined") {
        closest(token, identifiers(source))
    } else {
        None
    };
    pick.map(|s| format!("did you mean '{s}'?"))
}

fn help_for(message: &str) -> Option<String> {
    let lower = message.to_lowercase();
    if lower.contains("rv64-only instruction") {
        return Some("an RV64 program? add --xlen=64 to the command; or use the 32-bit form".into());
    }
    if lower.starts_with("invalid register") {
        return Some("registers are x0 to x31, or ABI names such as zero, ra, sp, a0-a7, t0-t6, s0-s11".into());
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn equally_close_names_prefer_the_one_with_every_typed_letter() {
        let said = |typed: &str| sim_engine::assemble(&format!("{typed} t0, t0, 1\n")).unwrap_err()[0].message.clone();
        assert!(refine_suggestion(&said("adi")).contains("did you mean 'addi'?"));
        assert!(refine_suggestion(&said("adddi")).contains("did you mean 'addi'?"));
        assert_eq!(refine_suggestion("invalid register 'x99'"), "invalid register 'x99'");
        assert_eq!(closest("adi", ["add", "addi"]), Some("addi"));
        // One letter away, or every typed letter in order. Not a wild guess.
        assert_eq!(said("def"), "unknown instruction 'def'");
        assert_eq!(said("print"), "unknown instruction 'print'");
        assert!(said("eclal").contains("did you mean 'ecall'?"));
        assert_eq!((closest("def", ["beq", "ret"]), closest("fnsh", ["finish"])), (None, Some("finish")));
        // Every name on the list is one the engine really has.
        for (names, xlen) in [(INSTRUCTIONS, 32), (RV64_INSTRUCTIONS, 64)] {
            for name in names {
                let known = match xlen {
                    32 => sim_engine::assemble(name).map(|_| ()).map_err(|e| e[0].message.clone()),
                    _ => sim_engine::assemble64(name).map(|_| ()).map_err(|e| e[0].message.clone()),
                };
                assert!(known.err().is_none_or(|m| !m.starts_with("unknown instruction")), "{name}");
            }
        }
    }

    const SRC: &str = "addi x1, x0, 5\nadddi x2, x1, 3\nadd x3, x1, x99\nloop: beq x1, x2, lopp\n";

    #[test]
    fn a_typed_mistake_is_one_plain_sentence_with_a_suggestion() {
        for (message, says) in [
            ("unknown instruction 'adi': did you mean 'addi'?", "adi is not an instruction. Did you mean addi?"),
            ("unknown instruction 'zzzz'", "zzzz is not an instruction."),
            ("label 'lop' not found", "There is no label called lop in this program."),
            ("'add' expects 3 operand(s), got 2", "add expects 3 values after it, got 2."),
            ("invalid register 't9'", "Invalid register t9."),
        ] {
            assert_eq!(typed_mistake(message), says);
        }
    }

    fn plain(d: &Diagnostic) -> String {
        d.render(&Paint::fixed(false, true), 80)
    }

    #[test]
    fn snapshot_unknown_instruction_plain() {
        let d = Diagnostic::from_engine("bad.s", SRC, 2, "unknown instruction 'adddi': did you mean 'addi'?");
        assert_eq!(
            plain(&d),
            "error: unknown instruction 'adddi'\n --> bad.s:2:1\n  |\n2 | adddi x2, x1, 3\n  | ^^^^^ did you mean 'addi'?\n"
        );
    }

    #[test]
    fn snapshot_unknown_instruction_color() {
        let d = Diagnostic::from_engine("bad.s", SRC, 2, "unknown instruction 'adddi': did you mean 'addi'?");
        let s = d.render(&Paint::fixed(true, true), 80);
        assert_eq!(
            s,
            "\x1b[1;31merror\x1b[0m\x1b[1m:\x1b[0m \x1b[1munknown instruction 'adddi'\x1b[0m\n \
             \x1b[34m-->\x1b[0m bad.s:2:1\n  \x1b[34m|\x1b[0m\n\x1b[34m2\x1b[0m \x1b[34m|\x1b[0m adddi x2, x1, 3\n  \
             \x1b[34m|\x1b[0m \x1b[1;31m^^^^^\x1b[0m \x1b[1;36mdid you mean 'addi'?\x1b[0m\n"
        );
        // Without colour, the same text with every escape removed.
        let stripped: String = {
            let mut out = String::new();
            let mut esc = false;
            for c in s.chars() {
                if esc {
                    esc = c != 'm';
                } else if c == '\x1b' {
                    esc = true;
                } else {
                    out.push(c);
                }
            }
            out
        };
        assert_eq!(stripped, plain(&d));
    }

    #[test]
    fn snapshot_register_help() {
        let d = Diagnostic::from_engine("bad.s", SRC, 3, "invalid register 'x99'");
        assert_eq!(
            plain(&d),
            "error: invalid register 'x99'\n --> bad.s:3:13\n  |\n3 | add x3, x1, x99\n  |             ^^^\n  \
             = help: registers are x0 to x31, or ABI names such as zero, ra, sp, a0-a7,\n          t0-t6, s0-s11\n"
        );
    }

    #[test]
    fn label_suggestion_from_source() {
        let d = Diagnostic::from_engine("bad.s", SRC, 4, "label 'lopp' not found");
        assert_eq!(d.col, Some(19));
        assert_eq!(d.suggestion.as_deref(), Some("did you mean 'loop'?"));
    }

    #[test]
    fn undeclared_identifier_suggestion() {
        let src = "int main() {\n  int count = 1;\n  return conut;\n}\n";
        let d = Diagnostic::from_engine("p.c", src, 3, "'conut' is not declared");
        assert_eq!(d.col, Some(10));
        assert_eq!(d.suggestion.as_deref(), Some("did you mean 'count'?"));
        // one-letter names never get a guess
        let d = Diagnostic::from_engine("p.c", "int x;\nreturn y;\n", 2, "'y' is not declared");
        assert_eq!(d.suggestion, None);
    }

    #[test]
    fn warning_severity_is_yellow() {
        let mut d = Diagnostic::from_engine("a.s", "nop\n", 1, "odd 'nop'");
        d.severity = Severity::Warning;
        let s = d.render(&Paint::fixed(true, true), 80);
        assert!(s.starts_with("\x1b[1;33mwarning\x1b[0m"));
        assert!(s.contains("\x1b[1;33m^^^\x1b[0m"));
    }

    #[test]
    fn transposed_letters_are_one_edit() {
        assert_eq!(edit_distance("rnu", "run"), 1);
        assert_eq!(closest("rnu", ["run", "tui", "demo"]), Some("run"));
        assert_eq!(closest("trnaslate", ["translate", "tui"]), Some("translate"));
    }

    #[test]
    fn no_line_known() {
        let d = Diagnostic::from_engine("p.c", "", 0, "unsupported: floating point");
        assert_eq!(plain(&d), "error: unsupported: floating point\n--> p.c\n");
    }

    #[test]
    fn suggestion_tail_is_kept() {
        let (m, s) = split_suggestion("unknown instruction 'x': did you mean 'y'? (RV64IM only)");
        assert_eq!(m, "unknown instruction 'x' (RV64IM only)");
        assert_eq!(s.as_deref(), Some("did you mean 'y'?"));
    }

    #[test]
    fn long_lines_fit_80_columns() {
        let long = format!("{}adddi x1, x2, 3", "    nop; ".repeat(20));
        let d = Diagnostic::from_engine("w.s", &long, 1, "unknown instruction 'adddi'");
        let out = plain(&d);
        for line in out.lines() {
            assert!(line.chars().count() <= 80, "{line}");
        }
        let caret = out.lines().find(|l| l.contains('^')).unwrap();
        let src = out.lines().find(|l| l.contains("adddi x1")).unwrap();
        let at = caret.find('^').unwrap();
        assert_eq!(&src[src.char_indices().nth(at).unwrap().0..][..5], "adddi");
    }

    #[test]
    fn ascii_mode_has_no_unicode() {
        let long = format!("{}adddi x1, x2, 3", "    nop; ".repeat(20));
        let d = Diagnostic::from_engine("w.s", &long, 1, "unknown instruction 'adddi'");
        assert!(d.render(&Paint::fixed(false, false), 80).is_ascii());
    }

    #[test]
    fn rv64_only_instruction_names_the_flag() {
        let src = "ld x5, 0(x6)\n";
        let msg = "'ld' is an RV64-only instruction and is not valid for RV32: switch the simulator to RV64, or use the 32-bit form";
        let d = Diagnostic::from_engine("wide.s", src, 1, msg);
        let text = plain(&d);
        assert!(!text.contains("switch the simulator"), "{text}");
        assert!(text.contains("= help: an RV64 program? add --xlen=64 to the command; or use the 32-bit form"), "{text}");
        crate::snapshots::check("diag.rv64-only.nocolor", &text);
        let color = d.render(&Paint::fixed(true, true), 80);
        crate::snapshots::check("diag.rv64-only.color", &crate::snapshots::mark_ansi(&color));
    }
}
