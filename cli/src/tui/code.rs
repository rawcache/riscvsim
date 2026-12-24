//! The languages a program can be written in, and what the engine makes of
//! them: compiling to RISC-V, translating to another language, and why a
//! program is refused, in plain words.

use crate::machine::{self, Machine};
use crate::explain;
use sim_engine::report;
use std::collections::BTreeSet;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Lang {
    C,
    Cpp,
    Rust,
    Asm,
}

impl Lang {
    pub const ALL: [Lang; 4] = [Lang::C, Lang::Cpp, Lang::Rust, Lang::Asm];

    pub fn name(self) -> &'static str {
        match self {
            Lang::C => "C",
            Lang::Cpp => "C++",
            Lang::Rust => "Rust",
            Lang::Asm => "RISC-V",
        }
    }

    /// The ending of a file in this language, also what `/to` calls it.
    pub fn ending(self) -> &'static str {
        match self {
            Lang::C => "c",
            Lang::Cpp => "cpp",
            Lang::Rust => "rs",
            Lang::Asm => "s",
        }
    }

    /// The word for `/to`.
    pub fn word(self) -> &'static str {
        match self {
            Lang::Rust => "rust",
            Lang::Asm => "asm",
            other => other.ending(),
        }
    }

    pub fn parse(word: &str) -> Option<Self> {
        Some(match word.to_ascii_lowercase().as_str() {
            "c" => Lang::C,
            "cpp" | "c++" | "cc" | "cxx" => Lang::Cpp,
            "rust" | "rs" => Lang::Rust,
            "asm" | "s" | "risc-v" | "riscv" | "rv32" | "rv64" => Lang::Asm,
            _ => return None,
        })
    }

    /// The language of a file, from its ending. `None` is a file `/open`
    /// does not list; it is read as RISC-V when it is named in full.
    pub fn of_file(name: &str) -> Option<Self> {
        let (_, ending) = name.rsplit_once('.')?;
        Some(match ending.to_ascii_lowercase().as_str() {
            "c" => Lang::C,
            "cpp" | "cc" | "cxx" => Lang::Cpp,
            "rs" => Lang::Rust,
            "s" | "asm" => Lang::Asm,
            _ => return None,
        })
    }

    pub fn compiled(self) -> bool {
        self != Lang::Asm
    }

    pub fn key(self, xlen: u32) -> &'static str {
        match self {
            Lang::C => "c",
            Lang::Cpp => "cpp",
            Lang::Rust => "rust",
            Lang::Asm if xlen == 64 => "rv64",
            Lang::Asm => "rv32",
        }
    }
}

/// The RISC-V that runs for a program.
#[derive(Clone, Debug, Default)]
pub struct Built {
    pub asm: String,
    pub xlen: u32,
    /// The source line of each line of `asm`, where the engine knows it.
    pub lines: Vec<Option<usize>>,
    /// The functions in `asm`, and where their variables live.
    pub functions: Vec<Function>,
}

type Refused = (usize, String);

/// Compile `source` for `xlen` registers. A program that fails at 32 bits
/// and works at 64 needs 64-bit values, so it gets them.
pub fn build(lang: Lang, source: &str, xlen: u32) -> Result<Built, Refused> {
    if lang == Lang::Asm {
        return Ok(Built { asm: source.to_string(), xlen, ..Built::default() });
    }
    compile(lang, source, xlen).or_else(|refused| if xlen == 32 { compile(lang, source, 64).map_err(|_| refused) } else { Err(refused) })
}

/// [`build`] for exactly this width.
pub fn compile(lang: Lang, source: &str, xlen: u32) -> Result<Built, Refused> {
    let rows = sim_engine::translate_annotated(lang.key(xlen), xlen, source).map_err(|e| (e.line, e.message))?;
    let lines = rows.iter().map(|row| row.source_line).collect();
    let asm: String = rows.iter().map(|row| format!("{}\n", row.text)).collect();
    // The instructions have to assemble too, or nothing would run.
    machine::build(&asm, xlen).map_err(|errors| (0, errors.into_iter().next().map_or_else(String::new, |(_, message)| message)))?;
    let functions = functions(&asm, source);
    Ok(Built { asm, xlen, lines, functions })
}

// ---------------------------------------------------------------------------
// Translating
// ---------------------------------------------------------------------------

/// What is known about a translation.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Verdict {
    /// Both were run, and they end with the same answer.
    Same,
    /// It runs, but `main` returns this instead of the program's answer.
    Returns(i64),
    /// It compiles. The run is too long to compare here.
    Unchecked,
    /// It is not a complete program: good for reading, not for running.
    Reading,
    /// It is right, but it has something riscvsim cannot run in this language.
    CopyOnly(&'static str),
}

#[derive(Clone, Debug)]
pub struct Translation {
    pub text: String,
    pub verdict: Verdict,
}

/// Why a program cannot become another language.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refusal {
    /// The line of the user's program, when it is one.
    pub line: Option<usize>,
    pub text: String,
}

/// Comparing two runs stops here.
const COMPARE_LIMIT: u64 = 20_000;

/// How a program ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Outcome {
    /// The register with the answer.
    #[cfg_attr(not(test), allow(dead_code))]
    pub reg: u8,
    pub value: i64,
    pub printed: String,
}

/// The answer a program ends with, if it ends in time.
pub fn outcome(asm: &str, xlen: u32, limit: u64) -> Option<Outcome> {
    let mut machine = machine::build(asm, xlen).ok()?.machine;
    let mut cycle = 0;
    while !machine.halted() {
        if cycle == limit {
            return None;
        }
        machine.step_cycle();
        cycle += 1;
    }
    let snap = machine.snapshot();
    if snap.halt.as_ref().is_none_or(|halt| halt.kind != "complete") {
        return None;
    }
    let reg = explain::answer(&machine)?;
    // A language's int has 32 bits at either register width.
    Some(Outcome { reg, value: i64::from(snap.registers[reg as usize] as u32 as i32), printed: snap.printed.clone() })
}

/// Put `source` into `to`, through C when there is no direct way.
pub fn translate(from: Lang, to: Lang, source: &str, built: &Built) -> Result<Translation, Refusal> {
    if to == Lang::Asm {
        return Ok(Translation { text: built.asm.clone(), verdict: Verdict::Same });
    }
    let own = |(line, message): Refused| {
        let text = refusal_text(to, line, &message);
        Refusal { line: (line > 0).then_some(line), text }
    };
    let text = if from != Lang::Asm {
        report::translate(from.key(built.xlen), to.key(32), source).map_err(own)?
    } else {
        let (c, whole) = lift(source, built.xlen).map_err(own)?;
        if to == Lang::C {
            c
        } else if !whole {
            return Err(Refusal { line: None, text: format!("Its C version is only for reading, and {} has to start from that.", to.name()) });
        } else {
            // The line numbers here are lines of the C version.
            report::translate("c", to.key(32), &c).map_err(|(line, message)| {
                let text = refusal_text(to, line, &message);
                let text = match text.strip_prefix("Line ") {
                    Some(rest) => format!("In its C version, line {rest}"),
                    None => text,
                };
                Refusal { line: None, text }
            })?
        }
    };
    let text = tidy(&text);
    let verdict = match build(to, &text, 32) {
        // The engine's C++ is right. Running it is another matter.
        Err((_, message)) if to == Lang::Cpp => Verdict::CopyOnly(cannot_run(&message)),
        Err(_) if from == Lang::Asm => Verdict::Reading,
        // The line is one of the translation, which nobody has seen.
        Err((_, message)) => return Err(own((0, message))),
        Ok(there) => match (outcome(&built.asm, built.xlen, COMPARE_LIMIT), outcome(&there.asm, there.xlen, COMPARE_LIMIT)) {
            (Some(here), Some(there)) if here.printed != there.printed => Verdict::Unchecked,
            (Some(here), Some(there)) if here.value == there.value => Verdict::Same,
            (Some(_), Some(there)) => Verdict::Returns(there.value),
            _ => Verdict::Unchecked,
        },
    };
    Ok(Translation { text, verdict })
}

/// What riscvsim cannot run, from the reason it gives for not compiling it.
fn cannot_run(message: &str) -> &'static str {
    let lower = message.to_lowercase();
    if lower.contains("pointer") || lower.contains("address") {
        "pointers"
    } else if lower.contains("global") {
        "variables outside a function"
    } else {
        "all of this"
    }
}

/// RISC-V to C, and whether all of it became C.
fn lift(source: &str, xlen: u32) -> Result<(String, bool), Refused> {
    if xlen == 64 {
        // The engine's C for RV64 is a sketch, not a program.
        return report::translate("rv64", "c", source).map(|c| (c, false));
    }
    sim_engine::lift_to_c(source, &sim_engine::LiftOptions::simulator())
        .map(|lifted| (lifted.c, lifted.complete))
        .map_err(|e| (e.line, e.message))
}

/// Leave out the engine's notes about itself.
fn tidy(text: &str) -> String {
    let note = |line: &str| {
        let line = line.trim();
        line.starts_with("// Generated by") || line.starts_with("// Compilable within") || line.starts_with("/* registers left set")
    };
    let kept: Vec<&str> = text.lines().filter(|line| !note(line)).collect();
    format!("{}\n", kept.join("\n").trim_matches('\n'))
}

// ---------------------------------------------------------------------------
// Refusals in plain words
// ---------------------------------------------------------------------------

/// The engine's wording as sentences: no labels, dashes or half sentences.
fn sentences(message: &str) -> String {
    let mut text = message.to_string();
    for label in ["unsupported on RV32: ", "unsupported: "] {
        text = text.replace(label, "");
    }
    for joint in [" \u{2014} ", "; ", " - "] {
        text = text.replace(joint, ". ");
    }
    let text = text.replace('\u{2014}', ", ").replace('\u{b7}', ",");
    let mut out = String::new();
    let mut start = true;
    for c in text.trim().chars() {
        if start && c.is_alphabetic() {
            out.extend(c.to_uppercase());
        } else {
            out.push(c);
        }
        start = if c.is_whitespace() { start } else { false };
        if out.ends_with(". ") {
            start = true;
        }
    }
    if !out.ends_with(['.', '?', '!']) {
        out.push('.');
    }
    out
}

/// A missing `;` is found at the next word, which is often a line further
/// down. Point at the line that needs it, and say so.
pub fn missing_end(source: &str, line: usize, message: &str) -> Option<(usize, String)> {
    let found = message.to_lowercase().strip_prefix("expected ';', found ").map(|_| crate::diag::quoted_token(&message[13..]))?;
    let bare = |text: &str| text.split("//").next().unwrap_or("").trim().to_string();
    let lines: Vec<String> = source.lines().map(bare).collect();
    let here = lines.get(line.checked_sub(1)?).map_or("", String::as_str);
    if found.is_some_and(|word| !here.starts_with(&word)) {
        return None;
    }
    let before = lines.iter().take(line - 1).rposition(|text| !text.is_empty())?;
    Some((before + 1, "Put a ; at the end.".into()))
}

/// Is this about something real that riscvsim leaves out, not a mistake?
pub fn unsupported(message: &str) -> bool {
    let lower = message.to_lowercase();
    ["unsupported", "not supported", "not translatable", "not yet", "floating", "#include", "string", "char literal"]
        .iter()
        .any(|w| lower.contains(w))
}

/// Why a program does not compile, and what to use instead.
pub fn error_text(lang: Lang, message: &str) -> String {
    let lower = message.to_lowercase();
    let whole = if lang == Lang::Rust { "i32" } else { "int" };
    let quoted = crate::diag::quoted_token(message);
    if lower.contains("floating") {
        return format!("Numbers with a decimal point are not supported. Use {whole} instead.");
    }
    if let (true, Some(name)) = (lower.contains("call to '"), &quoted) {
        return format!("There is no function called {name} here. Write it in this file, or take the call out.");
    }
    if lower.contains("string/char literal") {
        return format!("Text in quotes can only be printed. Use {whole} numbers instead.");
    }
    let refused = ["unsupported", "not supported", "not translatable", "not yet"].iter().any(|w| lower.contains(w));
    let helps = ["use ", "write ", "instead", "declare", "call only", "give ", "put "].iter().any(|w| lower.contains(w));
    let text = sentences(message);
    if refused && !helps {
        return format!("{text} Use {whole} values, lists, loops and functions instead.");
    }
    text
}

/// Why line `line` keeps a program from becoming `to`.
fn refusal_text(to: Lang, line: usize, message: &str) -> String {
    let name = to.name();
    let lower = message.to_lowercase();
    let at = |what: &str| if line > 0 { format!("Line {line} {what}") } else { format!("This program {what}") };
    if lower.contains("array indexes") {
        return at(&format!("picks an item that is outside its list. {name} does not allow that."));
    }
    if lower.contains("uninitialized") {
        return at(&format!("has a variable or a list that may have no value yet. {name} needs one first."));
    }
    if lower.contains("can be compiled to risc-v assembly") {
        let what = if lower.contains("pointers") { "uses a pointer, a list outside a function, or text" } else { "uses a type of its own" };
        return at(&format!("{what}. That runs, but it cannot become {name} yet."));
    }
    let text = sentences(message);
    if line > 0 { format!("Line {line}: {text}") } else { text }
}

// ---------------------------------------------------------------------------
// Writing your own
// ---------------------------------------------------------------------------

/// The short program that `/new` starts with.
pub fn starter(lang: Lang) -> &'static str {
    match lang {
        Lang::C => "// Change me, then press Esc.\n#include <stdio.h>\n\nint main() {\n    int a = 5;\n    int b = 3;\n    printf(\"%d\\n\", a + b);\n    return 0;\n}\n",
        Lang::Cpp => "// Change me, then press Esc.\n#include <iostream>\n\nint main() {\n    int a = 5;\n    int b = 3;\n    std::cout << a + b << std::endl;\n    return 0;\n}\n",
        Lang::Rust => "// Change me, then press Esc.\nfn main() {\n    let a = 5;\n    let b = 3;\n    println!(\"{}\", a + b);\n}\n",
        Lang::Asm => "# Change me, then press Esc.\naddi t0, zero, 5\naddi t1, zero, 3\nadd  a0, t0, t1\nli   a7, 1      # 1 prints the number in a0\necall\n",
    }
}

/// Is this a program of its own, not a piece of one?
pub fn whole_program(text: &str) -> bool {
    guess(text).is_none_or(|lang| lang == Lang::Asm) || text.contains("main")
}

/// Is this a line of RISC-V: a label, a directive or an instruction?
fn assembly(line: &str) -> bool {
    let line = explain::code_part(line).trim();
    let after = line.split_once(':').filter(|(label, _)| !label.contains([' ', '(', '"', '\'']));
    let rest = after.map_or(line, |(_, rest)| rest.trim());
    let (word, values) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
    let word = word.to_ascii_lowercase();
    let directive = word.strip_prefix('.').is_some_and(|name| name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'));
    // "j = 1" and "not (a)" are other languages.
    directive || (crate::diag::is_instruction(&word) && !values.trim_start().starts_with(['=', '(', '+', '"', '\'']))
}

/// The language `text` is written in, from the words in it. `None` when it
/// is clearly none of the four.
pub fn guess(text: &str) -> Option<Lang> {
    let bare = |line: &str| line[..[line.find("//"), line.find("/*")].into_iter().flatten().min().unwrap_or(line.len())].trim().to_string();
    let lines: Vec<String> = text.lines().map(bare).filter(|line| !line.is_empty()).collect();
    let any = |test: &dyn Fn(&str) -> bool| lines.iter().any(|line| test(line));
    let words = |line: &str, wanted: &[&str]| line.split(|c: char| !c.is_alphanumeric() && c != '_').any(|w| wanted.contains(&w));
    let braces = any(&|line| line.contains(['{', '}']) || line.ends_with(';') || line.starts_with("#include"));
    if !braces {
        // Comments may be all there is so far, and one mistake is no reason
        // to call it something else.
        let code: Vec<&str> = text.lines().map(|line| explain::code_part(line).trim()).filter(|line| !line.is_empty()).collect();
        let fits = code.iter().filter(|line| assembly(line)).count();
        let labels = code.iter().filter(|line| line.ends_with(':') && !line.contains([' ', '('])).count();
        return (code.is_empty() || (fits > 0 && 2 * (fits + labels) >= code.len())).then_some(Lang::Asm);
    }
    // Words that begin a line of JavaScript, Go, Java or C#, and data that
    // only has braces.
    let foreign = ["function", "func", "package", "import", "export", "interface", "def", "elif"];
    let untyped = |line: &str| line.strip_prefix("const ").is_some_and(|rest| rest.split_whitespace().nth(1) == Some("="));
    let started = |line: &str| untyped(line) || words(line.split([' ', '(']).next().unwrap_or(""), &foreign);
    let elsewhere = any(&|line| started(line) || line.contains("console.log") || line.contains("System.") || line.contains("fmt."));
    let nothing = !any(&|line| line.contains([';', '(']) || line.starts_with("#include"));
    let ours = text.contains("int main") || text.contains("fn main");
    if nothing || (elsewhere && !ours && !Lang::ALL.into_iter().any(|lang| lang.compiled() && build(lang, text, 32).is_ok())) {
        return None;
    }
    if any(&|line| words(line, &["fn", "let", "impl", "println"]) || line.starts_with("use ")) {
        return Some(Lang::Rust);
    }
    let cpp = ["class", "namespace", "template", "using", "nullptr", "constexpr", "cout", "std", "auto", "public", "iostream", "vector"];
    if any(&|line| words(line, &cpp) || ["int&", "int &", "bool&", "bool &"].iter().any(|w| line.contains(w) && !line.contains("&&"))) {
        return Some(Lang::Cpp);
    }
    // Some C++ has no word that gives it away.
    let works = |lang| build(lang, text, 32).is_ok();
    Some(if !works(Lang::C) && works(Lang::Cpp) { Lang::Cpp } else { Lang::C })
}

/// The language of a program read as RISC-V, when its `line` is plainly not
/// RISC-V but C, C++ or Rust.
pub fn mistaken(source: &str, line: usize) -> Option<Lang> {
    let text = source.lines().nth(line.checked_sub(1)?)?;
    let text = text.split("//").next().unwrap_or("").trim();
    let shaped = text.ends_with([';', '{', '}']) || (text.contains('(') && text.ends_with(')') && !assembly(text));
    guess(source).filter(|lang| shaped && lang.compiled())
}

/// `source` with `typed` as its last instruction, and the line it is on. It
/// goes ahead of an `ecall` that ends the program, or it would never run.
pub fn with_instruction(source: &str, typed: &str) -> (String, usize) {
    let mut lines: Vec<&str> = source.lines().collect();
    // An ecall that prints is not the end: the program goes on after it.
    let number = lines.iter().rev().find_map(|line| {
        let mut words = explain::words(explain::code_part(line));
        (words.next() == Some("li") && matches!(words.next(), Some("a7" | "x17"))).then(|| words.next().and_then(|n| n.parse().ok()))
    });
    let prints = number.flatten().is_some_and(sim_engine::print::prints);
    let ends = |line: &str| match explain::code_part(line).trim() {
        "ecall" => !prints,
        "ebreak" => true,
        _ => false,
    };
    let last = lines.iter().rposition(|line| !explain::code_part(line).trim().is_empty());
    let section = lines.iter().rev().map(|line| explain::code_part(line).trim()).find(|line| {
        [".text", ".data", ".rodata", ".bss", ".section"].iter().any(|name| line.starts_with(name))
    });
    let at = match last {
        Some(at) if ends(lines[at]) && !ends(typed) => at,
        _ => {
            if section.is_some_and(|name| !name.contains(".text")) {
                lines.push(".text");
            }
            lines.len()
        }
    };
    lines.insert(at, typed);
    (format!("{}\n", lines.join("\n")), at + 1)
}

// ---------------------------------------------------------------------------
// Variables
// ---------------------------------------------------------------------------

/// A function in the compiled code.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Function {
    /// Its first and last instruction lines (1-based) in the assembly.
    first: usize,
    last: usize,
    /// The line from which its stack frame is certainly in place.
    settled: usize,
    pub variables: Vec<Slot>,
}

/// A variable's place on the stack, as an offset from `sp`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Slot {
    pub name: String,
    pub offset: u64,
    pub size: usize,
}

/// `sw t0, 32(sp)` is (4, 32): how many bytes go where on the stack.
fn stack_store(text: &str) -> Option<(usize, u64)> {
    let (op, rest) = text.trim().split_once(char::is_whitespace)?;
    let size = match op {
        "sb" => 1,
        "sh" => 2,
        "sw" => 4,
        "sd" => 8,
        _ => return None,
    };
    let (_, place) = rest.split_once(',')?;
    let offset = place.trim().split_once("(sp)")?.0;
    Some((size, offset.trim().parse().ok()?))
}

/// The functions in `asm`. A name with two places, or a place with two
/// names, cannot be told apart, so it is left out.
fn functions(asm: &str, source: &str) -> Vec<Function> {
    let word = |c: char| c.is_alphanumeric() || c == '_';
    let words: BTreeSet<&str> = source.split(|c| !word(c)).collect();
    let mut found: Vec<Function> = Vec::new();
    // The engine calls the second variable named b in a function b_2.
    let mut again: Vec<(usize, String)> = Vec::new();
    let mut label = false;
    let mut count = 0;
    for (i, text) in asm.lines().enumerate() {
        let code = explain::code_part(text).trim();
        if code.is_empty() {
            continue;
        }
        if code.ends_with(':') {
            label = true;
            continue;
        }
        let line = i + 1;
        let flat = code.split_whitespace().collect::<Vec<_>>().join(" ");
        if label && flat.starts_with("addi sp, sp, -") {
            found.push(Function { first: line, last: line, settled: usize::MAX, variables: Vec::new() });
            count = 0;
        }
        label = false;
        let Some(function) = found.last_mut() else { continue };
        function.last = line;
        // The new sp is saved while the third instruction is in Execute.
        if count == 2 {
            function.settled = line;
        }
        count += 1;
        let name = text.split_once('#').map(|(_, name)| name.trim()).unwrap_or("");
        if let Some((base, number)) = name.rsplit_once('_').filter(|_| !words.contains(name)) {
            if words.contains(base) && number.parse::<u32>().is_ok() {
                again.push((line, base.to_string()));
            }
        }
        if let (Some((size, offset)), true) = (stack_store(code), name.chars().all(word) && words.contains(name) && !name.is_empty()) {
            let slot = Slot { name: name.to_string(), offset, size };
            if !function.variables.contains(&slot) {
                function.variables.push(slot);
            }
        }
    }
    for function in &mut found {
        let all = function.variables.clone();
        let twice = |name: &str| again.iter().any(|(line, base)| base == name && (function.first..=function.last).contains(line));
        function.variables.retain(|slot| {
            !twice(&slot.name)
                && all.iter().filter(|other| other.name == slot.name).count() == 1
                && all.iter().filter(|other| other.offset < slot.offset + slot.size as u64 && slot.offset < other.offset + other.size as u64).count() == 1
        });
    }
    found
}

/// What the load or store on line `line` of `asm` is about, in the words of
/// the program: `i`, or `an item in list`.
pub fn variable_at(asm: &str, line: usize, source: &str) -> Option<String> {
    let (_, name) = asm.lines().nth(line.checked_sub(1)?)?.split_once('#')?;
    let name = name.trim();
    let word = |c: char| c.is_alphanumeric() || c == '_';
    let known = |name: &str| !name.is_empty() && name.chars().all(word) && source.split(|c| !word(c)).any(|w| w == name);
    if let Some((list, item)) = name.split_once('[').filter(|(list, _)| known(list)) {
        let number = item.strip_suffix(']').is_some_and(|n| n.parse::<u32>().is_ok());
        return Some(if number { name.to_string() } else { format!("an item in {list}") });
    }
    if known(name) {
        return Some(name.to_string());
    }
    // The engine calls the second variable named b in a function b_2.
    name.rsplit_once('_').filter(|(base, _)| known(base)).map(|(base, _)| base.to_string())
}

/// Watches the stack through the instructions that finish: where `sp` is,
/// and which places have been stored to since their function started.
#[derive(Clone, Debug, Default)]
pub struct Stack {
    /// Log numbers with what they did, so that going back can undo it.
    events: Vec<(u64, Event)>,
    start: u64,
    sp: u64,
    stored: BTreeSet<u64>,
    /// The next log number to read.
    pub seen: u64,
}

#[derive(Clone, Copy, Debug)]
enum Event {
    Sp(u64),
    Store(u64),
}

impl Stack {
    pub fn new(sp: u64) -> Self {
        Self { start: sp, sp, ..Self::default() }
    }

    fn apply(&mut self, event: Event) {
        match event {
            Event::Store(at) => {
                self.stored.insert(at);
            }
            Event::Sp(sp) => {
                // A new frame starts empty, and a finished one is gone.
                self.stored.retain(|at| *at >= sp.max(self.sp));
                self.sp = sp;
            }
        }
    }

    /// Take in what has finished since the last time.
    pub fn follow(&mut self, machine: &Machine) {
        if machine.log_seq() < self.seen {
            self.events.retain(|(seq, _)| *seq < machine.log_seq());
            (self.sp, self.stored) = (self.start, BTreeSet::new());
            for (_, event) in self.events.clone() {
                self.apply(event);
            }
        }
        for line in machine.log_since(self.seen.min(machine.log_seq())) {
            if line.kind != "instr" {
                continue;
            }
            let (code, change) = line.text.rsplit_once("  ").unwrap_or((&line.text, ""));
            let event = if let Some(change) = change.strip_prefix("x2: ") {
                change.split_once("-> ").and_then(|(_, sp)| number(sp)).map(Event::Sp)
            } else {
                stack_store(code).map(|(_, offset)| Event::Store(self.sp + offset))
            };
            if let Some(event) = event {
                self.events.push((line.seq, event));
                self.apply(event);
            }
        }
        self.seen = machine.log_seq();
    }

    /// The function that has `asm_line`, once its stack frame is in place.
    fn running<'a>(&self, built: &'a Built, asm_line: usize) -> Option<&'a Function> {
        built.functions.iter().find(|f| (f.first..=f.last).contains(&asm_line)).filter(|f| asm_line >= f.settled)
    }

    /// Where the running function's variables begin in memory.
    pub fn first_variable(&self, built: &Built, asm_line: usize) -> Option<u64> {
        self.running(built, asm_line)?.variables.iter().map(|slot| self.sp + slot.offset).min()
    }

    /// The variables of the function that has `asm_line`, with their values.
    pub fn variables(&self, built: &Built, asm_line: usize, machine: &Machine, source: &str) -> Vec<(String, i64)> {
        let Some(function) = self.running(built, asm_line) else {
            return Vec::new();
        };
        let word = |c: char| c.is_alphanumeric() || c == '_';
        let unsigned = source.split(|c| !word(c)).any(|w| ["unsigned", "u8", "u16", "u32", "u64"].contains(&w));
        function
            .variables
            .iter()
            .filter(|slot| self.stored.contains(&(self.sp + slot.offset)))
            .filter_map(|slot| {
                let bytes = machine.read_memory(self.sp + slot.offset, slot.size);
                let mut all = [if bytes.last()? & 0x80 == 0 { 0 } else { 0xff }; 8];
                all[..slot.size].copy_from_slice(&bytes);
                let value = i64::from_le_bytes(all);
                // Without its type, a big unsigned value looks negative.
                (value >= 0 || !unsigned).then(|| (slot.name.clone(), value))
            })
            .collect()
    }
}

/// A number the engine logged: decimal, or hex with or without groups.
fn number(text: &str) -> Option<u64> {
    let text = text.trim();
    match text.strip_prefix("0x") {
        Some(hex) => u64::from_str_radix(&hex.replace('_', ""), 16).ok(),
        None => text.parse::<i64>().ok().map(|n| n as u64),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn written_risc_v_that_prints_becomes_c() {
        let asm = ".data\nmsg: .string \"Hi\\n\"\n.text\nla a0, msg\nli a7, 4\necall\nli a0, 42\nli a7, 1\necall\nli a7, 10\necall\n";
        let built = build(Lang::Asm, asm, 32).unwrap();
        let c = translate(Lang::Asm, Lang::C, asm, &built).unwrap();
        assert_eq!(c.text, "#include <stdio.h>\n\nint main() {\n    printf(\"Hi\\n\");\n    printf(\"%d\", 42);\n    return 42;\n}\n");
        assert_eq!(c.verdict, Verdict::Same);
    }

    #[test]
    fn files_are_known_by_their_ending() {
        for (name, lang) in [("a.c", Lang::C), ("a.cpp", Lang::Cpp), ("a.cc", Lang::Cpp), ("a.rs", Lang::Rust), ("a.S", Lang::Asm)] {
            assert_eq!(Lang::of_file(name), Some(lang));
        }
        assert_eq!(Lang::of_file("notes.txt"), None);
        for lang in Lang::ALL {
            assert_eq!(Lang::parse(lang.word()), Some(lang));
        }
    }

    #[test]
    fn a_program_with_64_bit_values_gets_64_bit_registers() {
        let source = "int main() {\n    long long big = 5000000000;\n    big = big / 1000000000;\n    return (int)big;\n}\n";
        let built = build(Lang::C, source, 32).unwrap();
        assert_eq!(built.xlen, 64);
        assert_eq!(outcome(&built.asm, 64, 10_000), Some(Outcome { reg: 10, value: 5, printed: String::new() }));
        assert_eq!(build(Lang::C, "int main() { return 1; }\n", 32).unwrap().xlen, 32);
    }

    #[test]
    fn refusals_are_plain_sentences_that_say_what_to_use() {
        let cases = [
            (Lang::C, "int main() {\n    float x = 1.5;\n    return 0;\n}\n", 2, "Use int instead."),
            (Lang::C, "#include <math.h>\nint main() { return 0; }\n", 1, "Use only stdio.h"),
            (Lang::C, "#include <stdio.h>\nint main() {\n    int n = 1;\n    scanf(\"%d\", n);\n    return 0;\n}\n", 4, "This program uses scanf from stdio.h. Of"),
            (Lang::C, "int main() {\n    printf(\"hi\");\n    return 0;\n}\n", 2, "To use printf, add #include <stdio.h> as the first line."),
            (Lang::C, "int main() {\n    printf(\"hi\");\n    return 0;\n}\n", 2, ""),
            (Lang::Rust, "fn main() -> i32 {\n    let v = |x| x;\n    return 0;\n}\n", 2, "instead."),
            (Lang::Rust, "fn main() -> i32 {\n    let v: f64 = 1.0;\n    return 0;\n}\n", 2, ""),
            (Lang::Cpp, "class A {};\nint main() { return 0; }\n", 1, "instead."),
        ];
        for (lang, source, line, says) in cases {
            let (at, message) = build(lang, source, 32).unwrap_err();
            let text = error_text(lang, &message);
            println!("{}: line {at}: {message} => {text}", lang.name());
            assert_eq!(at, line, "{text}");
            assert!(text.contains(says), "{text}");
            assert!(text.ends_with('.') && !text.contains("nsupported") && !text.contains(['\u{2014}', '\u{b7}']), "{text}");
        }
    }

    #[test]
    fn a_missing_semicolon_is_on_the_line_that_needs_it() {
        for (lang, source, line) in [
            (Lang::C, "int main() {\n    int a = 5\n\n    // next\n    return a;\n}\n", 2),
            (Lang::C, "int main() {\n    return 5\n}\n", 2),
            (Lang::Cpp, "int main() {\n    int a = 5\n    return a;\n}\n", 2),
            (Lang::Rust, "fn main() -> i32 {\n    let a = 5\n    let b = 3;\n    return a + b;\n}\n", 2),
        ] {
            let (at, message) = build(lang, source, 32).unwrap_err();
            assert_eq!(missing_end(source, at, &message).map(|(line, _)| line), Some(line), "{at}: {message}");
        }
        assert_eq!(missing_end("int a b;\n", 1, "expected ';', found 'b'"), None);
    }

    #[test]
    fn loops_that_rust_counts_differently_still_become_rust() {
        for (head, rust) in [
            ("int i = 0; i <= 5; i++", "for i in 0..=5 {"),
            ("int i = 9; i > 5; i -= 2", "while i > 5 {"),
        ] {
            let source = format!("int main() {{\n    int s = 0;\n    for ({head}) {{\n        s += i;\n    }}\n    return s;\n}}\n");
            let built = build(Lang::C, &source, 32).unwrap();
            let done = translate(Lang::C, Lang::Rust, &source, &built).map_err(|r| r.text).unwrap();
            assert!(done.text.contains(rust), "{}", done.text);
            assert_eq!(done.verdict, Verdict::Same);
        }
    }

    #[test]
    fn cpp_that_cannot_run_here_is_shown_for_reading_and_copying() {
        for (source, what) in [
            ("void up(int *n) {\n    *n = *n + 1;\n}\nint main() {\n    int a = 1;\n    up(&a);\n    return a;\n}\n", "pointers"),
            ("int total = 4;\nint main() {\n    total = total + 1;\n    return total;\n}\n", "variables outside a function"),
        ] {
            let built = build(Lang::C, source, 32).unwrap();
            let done = translate(Lang::C, Lang::Cpp, source, &built).unwrap();
            assert_eq!((done.text.as_str(), done.verdict), (source, Verdict::CopyOnly(what)));
        }
    }

    #[test]
    fn a_refusal_names_the_line_of_the_program_it_is_about() {
        let source = "// The biggest one.\nint max(int *a, int n) { return a[0]; }\nint main() {\n    int v[2] = {4, 5};\n    return max(v, 2);\n}\n";
        let built = build(Lang::C, source, 32).unwrap();
        let refusal = translate(Lang::C, Lang::Rust, source, &built).map(|t| t.text).unwrap_err();
        assert_eq!(refusal.line, Some(2));
        assert!(refusal.text.starts_with("Line 2 uses a pointer"), "{}", refusal.text);
    }

    #[test]
    fn rust_has_lines_and_variables() {
        let source = "fn main() {\n    let mut sum = 0;\n    for i in 1..=5 {\n        sum += i;\n    }\n    println!(\"{}\", sum);\n}\n";
        for xlen in [32, 64] {
            let built = build(Lang::Rust, source, xlen).unwrap();
            for line in [2, 3, 4, 6] {
                assert!(built.lines.contains(&Some(line)), "RV{xlen}: nothing for line {line}");
            }
            let names: Vec<&str> = built.functions[0].variables.iter().map(|slot| slot.name.as_str()).collect();
            assert_eq!(names, ["sum", "i"], "RV{xlen}");
        }
    }

    #[test]
    fn what_rust_cannot_take_is_said_in_plain_words() {
        for (line, says) in [
            ("    int list[3];", "Line 3 has a variable or a list that may have no value yet. Rust needs one first."),
            ("    int list[3] = {1, 2, 3}; s = list[3];", "Line 3 picks an item that is outside its list. Rust does not allow that."),
        ] {
            let source = format!("int main() {{\n    int s = 0;\n{line}\n    list[0] = 4;\n    return s;\n}}\n");
            let built = build(Lang::C, &source, 32).unwrap();
            let refusal = translate(Lang::C, Lang::Rust, &source, &built).map(|t| t.text).unwrap_err();
            assert_eq!((refusal.line, refusal.text.as_str()), (Some(3), says));
        }
    }

    #[test]
    fn the_language_of_a_text_is_worked_out() {
        for lang in Lang::ALL {
            assert_eq!(guess(starter(lang)), Some(lang));
            let built = build(lang, starter(lang), 32).unwrap();
            assert_eq!(outcome(&built.asm, 32, 10_000).unwrap().printed.trim_end(), "8", "it prints its answer");
        }
        assert_eq!(guess("int main() {\n    int a = 1;\n    return a;\n}\n"), Some(Lang::C), "plain C++ is C too");
        assert_eq!(guess("#include <iostream>\nint main() {\n    std::cout << 1;\n}\n"), Some(Lang::Cpp));
        assert_eq!(guess("void up(int& n) { n++; }\nint main() {\n    int a = 1;\n    up(a);\n    return a;\n}\n"), Some(Lang::Cpp));
        assert_eq!(guess("#include <stdio.h>\nint main(void) {\n    return 0;\n}\n"), Some(Lang::C));
        assert_eq!(guess("# let it add; use t0\nloop:\n  addi t0, t0, 1  // fn\n  j loop\n"), Some(Lang::Asm));
        assert_eq!(guess("    .data\nx: .word 1, 2\n    .text\nla a0, x\n"), Some(Lang::Asm));
        // None of the four.
        for other in [
            "def add(a, b):\n    return a + b\n\nprint(add(1, 2))\n",
            "x = 5\nwhile x > 0:\n    x -= 1\nelse:\n    print(x)\n",
            "not (a)\nj = 1\nadd = j\n",
            "function add(a, b) {\n  return a + b;\n}\nconsole.log(add(1, 2));\n",
            "package main\n\nfunc main() {\n    fmt.Println(1)\n}\n",
            "{\n  \"name\": 1\n}\n",
            "Dear reader,\nthis is a letter.\n",
        ] {
            assert_eq!(guess(other), None, "{other}");
        }
        // One of them, with a mistake in it.
        assert_eq!(guess("adi t0, t0, 1\nadd t1, t0, t0\n"), Some(Lang::Asm));
        assert_eq!(guess("int main() {\n    float x = 1;\n    return 0\n}\n"), Some(Lang::C));
        assert_eq!(guess("const int size = 3;\nint main() {\n    float x = 1;\n    return size;\n}\n"), Some(Lang::C));
        for example in crate::tui::samples::EXAMPLES {
            assert_eq!(guess(example.source), Some(example.lang), "{}", example.title);
        }
    }

    #[test]
    fn a_typed_instruction_goes_where_it_runs() {
        assert_eq!(with_instruction("", "nop"), ("nop\n".into(), 1));
        assert_eq!(with_instruction("li a0, 1", "nop"), ("li a0, 1\nnop\n".into(), 2));
        assert_eq!(with_instruction("li a0, 1\necall # end\n", "nop"), ("li a0, 1\nnop\necall # end\n".into(), 2));
        // An ecall that prints does not end the program.
        let prints = "li a0, 1\nli a7, 1\necall\n";
        assert_eq!(with_instruction(prints, "nop"), (format!("{prints}nop\n"), 4));
        assert_eq!(with_instruction(&format!("{prints}li a7, 10\necall\n"), "nop").1, 5);
        let (text, at) = with_instruction(".text\nli a0, 1\n.data\nx: .word 4\n", "nop");
        assert_eq!((at, text.lines().nth(at - 2)), (6, Some(".text")));
        assert!(machine::build(&text, 32).is_ok());
    }

    #[test]
    fn loads_and_stores_know_their_variable() {
        let asm = "lw t0, 32(sp)  # i\nsw t0, 4(sp)  # b_2\nsw t0, 0(t0)  # list[\u{2026}]\nsw t0, 0(t0)  # list[2]\nsw t0, 0(t0)  # *\u{2026}\nnop\n";
        let named: Vec<Option<String>> = (1..=6).map(|n| variable_at(asm, n, "i b list")).collect();
        let named: Vec<Option<&str>> = named.iter().map(|n| n.as_deref()).collect();
        assert_eq!(named, [Some("i"), Some("b"), Some("an item in list"), Some("list[2]"), None, None]);
    }

    #[test]
    fn two_variables_with_one_name_are_left_out() {
        let source = "int main() {\n    int a = 1;\n    int b = 2;\n    if (a) {\n        int b = 3;\n        a += b;\n    }\n    return a + b;\n}\n";
        let built = build(Lang::C, source, 32).unwrap();
        let names: Vec<&str> = built.functions[0].variables.iter().map(|slot| slot.name.as_str()).collect();
        assert_eq!(names, ["a"]);
    }
}
