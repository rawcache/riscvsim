//! One plain-English sentence about what happened in a pipeline cycle.
//!
//! `riscvsim demo` (the lessons) uses [`cycle`]; the `tui` uses [`plain`],
//! which names values and keeps the program's own register names. Both read
//! only the engine's public per-cycle view (stall cause, forwards, flushes,
//! predictor, register writes), so neither needs engine changes.

use crate::machine::{Snap as Snapshot, StageState, StageView};

/// The mnemonic of an instruction's text: `"lw x1, 0(x2)"` -> `"lw"`.
pub fn mnemonic(text: &str) -> &str {
    text.split_whitespace().next().unwrap_or(text)
}

/// Instruction text that fits `room` columns without cutting a token:
/// spaces collapse first (`addi x1, x0, 5` -> `addi x1,x0,5`), then whole
/// operands drop from the right behind an ellipsis (`addi x1,x0…`), then
/// all operands (`addi…`). Only a mnemonic wider than the room is cut.
pub fn fit_instr(text: &str, room: usize, unicode: bool) -> String {
    let ellipsis = if unicode { "…" } else { "~" };
    let width = |s: &str| s.chars().count();
    let spaced: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if width(&spaced) <= room {
        return spaced;
    }
    let tight = spaced.replace(", ", ",");
    if width(&tight) <= room {
        return tight;
    }
    let (op, args) = tight.split_once(' ').unwrap_or((tight.as_str(), ""));
    let parts: Vec<&str> = args.split(',').filter(|a| !a.is_empty()).collect();
    for keep in (1..parts.len()).rev() {
        let s = format!("{op} {}{ellipsis}", parts[..keep].join(","));
        if width(&s) <= room {
            return s;
        }
    }
    let bare = format!("{op}{ellipsis}");
    if width(&bare) <= room {
        return bare;
    }
    if width(op) <= room {
        return op.to_string();
    }
    let mut cut: String = op.chars().take(room.saturating_sub(1)).collect();
    cut.push_str(ellipsis);
    cut
}

/// `"ra"` -> `"x1"`; names that are already `xN` pass through.
pub fn x_name(reg: &str) -> String {
    if reg.starts_with('x') && reg[1..].parse::<u8>().is_ok() {
        return reg.to_string();
    }
    if reg == "fp" {
        return "x8".into();
    }
    (0u8..32)
        .find(|r| sim_engine::assembler::abi_name(*r) == reg)
        .map(|r| format!("x{r}"))
        .unwrap_or_else(|| reg.to_string())
}

/// A register value as a learner reads it: decimal when small, hex when big.
#[cfg(test)]
fn value(v: u32) -> String {
    crate::machine::short_value(v as u64, 32)
}

fn number_word(n: usize) -> String {
    match n {
        1 => "one".into(),
        2 => "two".into(),
        3 => "three".into(),
        n => n.to_string(),
    }
}

fn stage<'a>(snap: &'a Snapshot, name: &str) -> Option<&'a StageView> {
    snap.stages.iter().find(|s| s.name == name)
}

fn stage_instr<'a>(snap: &'a Snapshot, name: &str) -> Option<&'a str> {
    stage(snap, name)
        .filter(|s| s.state == StageState::Normal)
        .and_then(|s| s.text.as_deref())
}

/// How a sentence names an in-flight instruction: its mnemonic, plus its
/// first operand when another instruction in the pipeline has the same
/// mnemonic ("addi x6 needs x5 from addi x5", never "addi needs x5 from addi").
fn name_of(snap: &Snapshot, text: &str) -> String {
    let m = mnemonic(text);
    let same = snap
        .stages
        .iter()
        .filter(|s| s.state == StageState::Normal)
        .filter_map(|s| s.text.as_deref())
        .filter(|t| mnemonic(t) == m)
        .count();
    match text.split_whitespace().nth(1).map(|op| op.trim_end_matches(',')) {
        // Registers are named one way in a sentence: "addi x6 needs x5", even when the source says t1 and t0.
        Some(op) if same > 1 && !op.is_empty() => format!("{m} {}", x_name(op)),
        _ => m.to_string(),
    }
}

/// Short plain-English definitions, shown the first time a lesson's
/// sentence uses the term: (phrase in the sentence, definition).
pub const GLOSSARY: &[(&str, &str)] = &[
    ("forwarded", "Forwarding: a result goes straight to the instruction that needs it, before it is written to its register."),
    ("pipeline register", "A pipeline register holds an instruction and its values between two stages."),
    ("must wait", "A stall: the instruction stays where it is for a cycle, and an empty slot (a bubble) moves on instead."),
    ("thrown away", "A flush: instructions fetched down the wrong path are removed before they change anything."),
];

/// For each sentence, the definitions of terms it is the first to use.
pub fn first_use_glosses(sentences: &[String]) -> Vec<Vec<&'static str>> {
    let mut seen = vec![false; GLOSSARY.len()];
    sentences
        .iter()
        .map(|s| {
            let mut out = Vec::new();
            for (i, (term, gloss)) in GLOSSARY.iter().enumerate() {
                if !seen[i] && s.contains(term) {
                    seen[i] = true;
                    out.push(*gloss);
                }
            }
            out
        })
        .collect()
}

fn is_jump(m: &str) -> bool {
    matches!(m, "j" | "jal" | "jalr" | "jr" | "ret" | "call" | "tail")
}

/// Two instructions with the same mnemonic, each named with its first
/// operand ("addi x6" and "addi x5"), or in full when that is the same too
/// ("addi x6, x6, 1" and "addi x6, x0, 0").
fn names_of_pair(a: &str, b: &str) -> (String, String) {
    let short = |text: &str| {
        let m = mnemonic(text);
        match text.split_whitespace().nth(1).map(|op| op.trim_end_matches(',')) {
            Some(op) if !op.is_empty() => format!("{m} {}", x_name(op)),
            _ => m.to_string(),
        }
    };
    let full = |text: &str| text.split_whitespace().collect::<Vec<_>>().join(" ");
    let (sa, sb) = (short(a), short(b));
    if sa == sb { (full(a), full(b)) } else { (sa, sb) }
}

/// What kind of event a cycle was, for summaries and styling.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Start,
    Plain,
    Forward,
    Stall,
    Flush,
    Branch,
    Done,
    Error,
}

/// The sentence for this cycle, plus what kind of cycle it was.
pub fn cycle(snap: &Snapshot) -> (Kind, String) {
    if snap.cycle == 0 {
        return (Kind::Start, "Nothing has happened yet. Each step moves every instruction one stage to the right.".into());
    }
    if let Some(halt) = &snap.halt {
        if halt.kind == "complete" {
            if let Some(w) = snap.view.reg_writes.first() {
                let by = stage(snap, "WB").and_then(|s| s.text.as_deref()).map(mnemonic).unwrap_or("the last instruction");
                return (Kind::Done, format!("{by} writes x{} = {}, and the program is finished.", w.reg, snap.value(w.after)));
            }
            return (Kind::Done, "The program finished: the last instruction has left the pipeline.".into());
        }
        return (Kind::Error, format!("The program stopped: {}.", halt.message.trim_end_matches('.')));
    }
    let view = &snap.view;

    if !view.flushed.is_empty() {
        let n = view.flushed.len();
        let thrown = if n == 1 { "one instruction was".to_string() } else { format!("{} instructions were", number_word(n)) };
        if let Some(p) = view.predictor.as_ref().filter(|p| p.mispredicted == Some(true)) {
            let m = mnemonic(&p.text);
            if is_jump(m) {
                return (Kind::Flush, format!("{m} jumps somewhere new, so {thrown} thrown away."));
            }
            let guess = if p.predicted_taken { "taken" } else { "not taken" };
            let real = if p.actual_taken == Some(true) { "it was taken" } else { "it fell through" };
            return (Kind::Flush, format!("The branch was wrong ({m} was guessed {guess}, but {real}), so {thrown} thrown away."));
        }
        return (Kind::Flush, format!("The program changed direction, so {thrown} thrown away."));
    }

    if let Some(reason) = &view.stall {
        // "load-use hazard: waiting for x1 from 'lw x1, 0(x2)'"
        let reg = reason
            .split("waiting for ")
            .nth(1)
            .and_then(|r| r.split_whitespace().next())
            .unwrap_or("a register");
        let producer_text = reason.split('\'').nth(1);
        let consumer_text = stage(snap, "ID").and_then(|s| s.text.as_deref());
        let (producer, consumer) = match (producer_text, consumer_text) {
            (Some(p), Some(c)) if mnemonic(p) == mnemonic(c) => names_of_pair(p, c),
            (p, c) => (
                p.map(|t| name_of(snap, t)).unwrap_or_else(|| "the load".into()),
                c.map(|t| name_of(snap, t)).unwrap_or_else(|| "the next instruction".into()),
            ),
        };
        return (
            Kind::Stall,
            format!("{producer} is reading memory. {consumer} must wait one cycle because it needs {reg} from {producer}."),
        );
    }

    if let Some(f) = view.forwards.first() {
        let (from_stage, latch) = if f.from == "exmem" { ("MEM", "EX/MEM") } else { ("WB", "MEM/WB") };
        let consumer_text = stage_instr(snap, "EX");
        let producer_text = stage(snap, from_stage).and_then(|s| s.text.as_deref());
        let (consumer, producer) = match (consumer_text, producer_text) {
            (Some(c), Some(p)) if mnemonic(c) == mnemonic(p) => names_of_pair(c, p),
            (c, p) => (
                c.map(|t| name_of(snap, t)).unwrap_or_else(|| "the instruction in EX".into()),
                p.map(|t| name_of(snap, t)).unwrap_or_else(|| "an earlier instruction".into()),
            ),
        };
        // Two values from two different instructions: name each source.
        if let Some(g) = view.forwards.iter().find(|g| g.from != f.from && x_name(&g.reg) != x_name(&f.reg)) {
            let other_stage = if g.from == "exmem" { "MEM" } else { "WB" };
            let other = stage(snap, other_stage).and_then(|s| s.text.as_deref());
            let (p1, p2) = match (producer_text, other) {
                (Some(a), Some(b)) => names_of_pair(a, b),
                _ => (producer.clone(), "an earlier instruction".into()),
            };
            return (
                Kind::Forward,
                format!(
                    "{consumer} needs {} from {p1} and {} from {p2}, so both are forwarded from pipeline registers and nobody waits.",
                    x_name(&f.reg),
                    x_name(&g.reg)
                ),
            );
        }
        let regs: Vec<String> = view.forwards.iter().map(|f| x_name(&f.reg)).collect();
        let what = if regs.len() > 1 && regs.iter().any(|r| *r != regs[0]) {
            format!("{} and {}", regs[0], regs[1])
        } else {
            regs[0].clone()
        };
        return (
            Kind::Forward,
            format!("{consumer} needs {what} from {producer}, so it is forwarded from the {latch} pipeline register and nobody waits."),
        );
    }

    if let Some(p) = view.predictor.as_ref().filter(|p| p.mispredicted == Some(false)) {
        let m = mnemonic(&p.text);
        if !is_jump(m) {
            let went = if p.actual_taken == Some(true) { "taken" } else { "not taken" };
            return (Kind::Branch, format!("{m} was guessed {went} and the guess was right, so nothing is thrown away."));
        }
    }

    if let Some(w) = view.reg_writes.first() {
        // "writes x5" already says which instruction it is.
        let by = stage(snap, "WB").and_then(|s| s.text.as_deref()).map(mnemonic).unwrap_or("an instruction");
        let reg = format!("x{}", w.reg);
        return (Kind::Plain, format!("{by} finishes and writes {reg} = {}.", snap.value(w.after)));
    }

    if let Some(text) = stage_instr(snap, "IF") {
        if snap.cycle == 1 {
            return (Kind::Plain, format!("The first instruction, {}, is fetched from memory.", mnemonic(text)));
        }
    }
    if let Some(text) = stage_instr(snap, "MEM") {
        let m = mnemonic(text);
        if m.starts_with('l') && m != "li" && m != "lui" && m != "la" {
            return (Kind::Plain, format!("{m} reads memory this cycle."));
        }
        if m.starts_with('s') && matches!(m, "sb" | "sh" | "sw" | "sd") {
            return (Kind::Plain, format!("{m} writes memory this cycle."));
        }
    }
    if let Some(text) = stage_instr(snap, "EX") {
        return (Kind::Plain, format!("{} is computing in the ALU; everything else moves one stage on.", name_of(snap, text)));
    }
    if let Some(text) = stage_instr(snap, "ID") {
        return (Kind::Plain, format!("{} is decoded and reads its source registers.", name_of(snap, text)));
    }
    if stage_instr(snap, "IF").is_none() {
        return (Kind::Plain, "Nothing is left to fetch, so the pipeline is emptying.".into());
    }
    (Kind::Plain, "Every instruction moves one stage to the right.".into())
}

// ---------------------------------------------------------------------------
// The tui's sentence: the program's own register names, and real values.
// ---------------------------------------------------------------------------

/// How the program itself writes each register: `t2` stays `t2`, `x7` stays
/// `x7`. A register the source never mentions follows the source's style.
#[derive(Clone, Debug)]
pub struct Names {
    /// Set when a compiler wrote the instructions, for a program in C, C++
    /// or Rust: the sentence then points at source lines and values.
    pub compiled: bool,
    /// The source line of the instruction in Execute.
    pub line: Option<usize>,
    /// What the load or store in Execute is about, such as `i`.
    pub variable: Option<String>,
    /// The text that this step printed, and whether one ecall did it.
    pub printed: Option<(String, bool)>,
    source: Vec<Option<String>>,
    numbered: bool,
}

/// The number of a register name in either style, or None for other words.
pub fn reg_index(word: &str) -> Option<u8> {
    if word == "fp" {
        return Some(8);
    }
    if let Some(n) = word.strip_prefix('x').and_then(|n| n.parse::<u8>().ok()) {
        return (n < 32).then_some(n);
    }
    crate::run::ABI_NAMES.iter().position(|n| *n == word).map(|i| i as u8)
}

pub fn words(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| !c.is_ascii_alphanumeric() && c != '_').filter(|w| !w.is_empty())
}

/// A source line without its comment.
pub fn code_part(line: &str) -> &str {
    let end = [line.find('#'), line.find("//")].into_iter().flatten().min().unwrap_or(line.len());
    &line[..end]
}

impl Names {
    pub fn new(source: &str) -> Self {
        let mut names: Vec<Option<String>> = vec![None; 32];
        for word in source.lines().flat_map(|l| words(code_part(l))) {
            if let Some(slot) = reg_index(word).and_then(|i| names.get_mut(i as usize)) {
                slot.get_or_insert_with(|| word.to_string());
            }
        }
        let used = |x: bool| names.iter().skip(1).flatten().filter(|n| n.starts_with('x') == x).count();
        let numbered = used(true) > used(false);
        Self { compiled: false, line: None, variable: None, printed: None, source: names, numbered }
    }

    pub fn name(&self, reg: u8) -> String {
        match self.source.get(reg as usize).and_then(|n| n.as_ref()) {
            Some(name) => name.clone(),
            None if self.numbered => format!("x{reg}"),
            None => crate::run::ABI_NAMES[reg as usize % 32].to_string(),
        }
    }

    /// Does the source mention this register?
    pub fn mentions(&self, reg: u8) -> bool {
        self.source.get(reg as usize).is_some_and(|n| n.is_some())
    }
}

/// What Execute worked on this cycle, at either register width.
#[derive(Clone, Debug, Default)]
pub struct Work {
    pub op: String,
    pub a: Option<u64>,
    pub b: Option<u64>,
    pub result: Option<u64>,
}

pub fn work(machine: &crate::machine::Machine) -> Option<Work> {
    use crate::machine::Machine;
    use sim_engine::{pipeline as p32, pipeline64 as p64};
    match machine {
        Machine::Rv32(p) => match p.snapshot().stages.get(2)?.latch? {
            p32::StageLatch::Ex(l) => Some(Work {
                op: format!("{:?}", l.alu_op).to_lowercase(),
                a: l.operand_a.map(u64::from),
                b: l.operand_b.map(u64::from),
                result: l.result.map(u64::from),
            }),
            _ => None,
        },
        Machine::Rv64(p) => match p.snapshot().stages.get(2)?.latch? {
            p64::StageLatch::Ex(l) => Some(Work {
                op: format!("{:?}", l.alu_op).to_lowercase(),
                a: l.operand_a,
                b: l.operand_b,
                result: l.result,
            }),
            _ => None,
        },
    }
}

/// The register that holds the program's answer: a0 when the program set
/// it, otherwise the last register written.
pub fn answer(machine: &crate::machine::Machine) -> Option<u8> {
    let regs = written(machine);
    if regs.contains(&10) { Some(10) } else { regs.last().copied() }
}

/// The last register the program wrote.
pub fn last_written(machine: &crate::machine::Machine) -> Option<u8> {
    written(machine).last().copied()
}

/// The registers written so far, in order, from the engine's log.
fn written(machine: &crate::machine::Machine) -> Vec<u8> {
    let log = machine.log_since(0);
    let written = |text: &str| {
        let change = text.rsplit("  ").next()?;
        let (reg, _) = change.split_once(": ").filter(|(_, c)| c.contains(" -> "))?;
        reg_index(reg)
    };
    log.iter().filter(|l| l.kind == "instr").filter_map(|l| written(&l.text)).collect()
}

/// True in the cycle an instruction is held back: Execute has nothing to do
/// because the instruction in Decode is waiting for memory.
pub fn waiting(snap: &Snapshot) -> bool {
    !snap.halted && stage(snap, "EX").is_some_and(|s| s.state == StageState::Stall)
}

fn count(n: u64, one: &str, many: &str) -> String {
    if n == 1 { format!("one {one}") } else { format!("{n} {many}") }
}

fn is_load(m: &str) -> bool {
    matches!(m, "lb" | "lbu" | "lh" | "lhu" | "lw" | "lwu" | "ld")
}

fn is_store(m: &str) -> bool {
    matches!(m, "sb" | "sh" | "sw" | "sd")
}

/// The longest sentence the tui draws; two lines at 60 columns.
pub const PLAIN_MAX: usize = 112;

/// The calculation in words ("8 + 5"), when the operation has a plain one.
fn calculation(snap: &Snapshot, work: &Work, text: &str) -> Option<String> {
    let a = work.a?;
    let v = |n: u64| snap.value(n);
    let written = || {
        let last = text.rsplit(',').next()?.trim();
        let (neg, digits) = last.strip_prefix('-').map_or((false, last), |d| (true, d));
        let n = match digits.strip_prefix("0x") {
            Some(hex) => i64::from_str_radix(hex, 16).ok()?,
            None => digits.parse::<i64>().ok()?,
        };
        Some(if neg { -n } else { n } as u64)
    };
    let op = work.op.as_str();
    // Adding a constant: the constant is whatever the answer moved by.
    if matches!(op, "addi" | "addiw") {
        let by = crate::machine::signed(work.result?.wrapping_sub(a), if op == "addiw" { 32 } else { snap.xlen });
        return Some(if by < 0 { format!("{} - {}", v(a), by.unsigned_abs()) } else { format!("{} + {}", v(a), v(by as u64)) });
    }
    let b = match work.b {
        Some(b) => b,
        None => written()?,
    };
    let (a, b) = (v(a), v(b));
    let base = op.strip_suffix('w').filter(|o| !o.is_empty()).unwrap_or(op);
    Some(match base {
        "add" => format!("{a} + {b}"),
        "sub" => format!("{a} - {b}"),
        "and" | "andi" => format!("{a} AND {b}"),
        "or" | "ori" => format!("{a} OR {b}"),
        "xor" | "xori" => format!("{a} XOR {b}"),
        "sll" | "slli" => format!("{a} shifted left by {b}"),
        "srl" | "srli" | "sra" | "srai" => format!("{a} shifted right by {b}"),
        "slt" | "slti" | "sltu" | "sltiu" => format!("whether {a} is less than {b}"),
        "mul" => format!("{a} times {b}"),
        "div" | "divu" => format!("{a} divided by {b}"),
        "rem" | "remu" => format!("the remainder of {a} divided by {b}"),
        _ => return None,
    })
}

/// Where the values that skipped the register file came from: the full
/// wording, then a shorter one for long numbers.
fn shortcut(snap: &Snapshot, names: &Names) -> Option<(String, String)> {
    let forwards = &snap.view.forwards;
    let first = forwards.first()?;
    let name = |reg: &str| reg_index(reg).map_or_else(|| reg.to_string(), |r| names.name(r));
    let source = stage_instr(snap, if first.from == "exmem" { "MEM" } else { "WB" }).map(mnemonic);
    if let (true, 1, Some(from)) = (names.compiled, forwards.len(), source) {
        let reg = name(&first.reg);
        return Some((
            format!("It gets {reg} = {} straight from the {from} ahead of it.", snap.value(first.value)),
            format!("{reg} comes straight from the {from} ahead."),
        ));
    }
    // The cycle after a wait: the value the instruction waited for is here.
    if stage(snap, "MEM").is_some_and(|s| s.state == StageState::Stall) {
        let from = stage(snap, "WB").and_then(|s| s.text.as_deref()).map_or("the load", mnemonic);
        let reg = name(&first.reg);
        return Some((
            format!("{reg} has arrived straight from {from}, so the wait is over."),
            format!("{reg} has arrived, so the wait is over."),
        ));
    }
    if forwards.len() > 1 {
        let ahead = if forwards.iter().any(|f| f.from != first.from) { "the two instructions ahead" } else if first.from == "exmem" { "the instruction ahead" } else { "an earlier instruction" };
        return Some((
            format!("Both numbers come straight from {ahead}, so it does not have to wait."),
            format!("Both come straight from {ahead}."),
        ));
    }
    let ahead = if first.from == "exmem" { "the instruction ahead" } else { "an earlier instruction" };
    let reg = name(&first.reg);
    Some((
        format!("{reg} comes straight from {ahead}, so it does not have to wait."),
        format!("{reg} comes straight from {ahead}."),
    ))
}

fn executing(snap: &Snapshot, names: &Names, work: &Work, text: &str) -> (Kind, String) {
    let m = mnemonic(text);
    if let Some(p) = snap.view.predictor.as_ref().filter(|p| p.mispredicted == Some(false)) {
        if is_jump(mnemonic(&p.text)) {
            return (Kind::Branch, format!("{m} jumps to another line. The processor guessed where, so nothing is dropped."));
        }
        let compared = match (work.a, work.b) {
            (Some(a), Some(b)) => format!("{m} compares {} and {}", snap.value(a), snap.value(b)),
            _ => format!("{m} decides where to go next"),
        };
        return (Kind::Branch, format!("{compared}. The processor guessed the branch right, so nothing is dropped."));
    }
    let rd = words(text).nth(1).and_then(reg_index).filter(|_| !is_store(m));
    let result = work.result.map(|r| snap.value(r)).unwrap_or_default();
    let target = rd.map(|r| names.name(r));
    let for_line = names.line.map(|n| format!(" for line {n}")).unwrap_or_default();
    let head = match (work.op.as_str(), &target) {
        ("ecall", _) if names.mentions(17) => {
            return (Kind::Plain, "ecall waits until everything before it has finished. Then it prints or ends the program, as a7 says.".into())
        }
        ("ecall" | "ebreak", _) => return (Kind::Plain, format!("{m} ends the program once everything before it has finished.")),
        ("fence", _) => return (Kind::Plain, "fence keeps memory reads and writes in order. It changes no register.".into()),
        (op, _) if is_load(op) && names.variable.is_some() => {
            format!("{m} is getting the address of {}, so it can read it next.", names.variable.as_deref().unwrap_or_default())
        }
        (op, _) if is_store(op) && names.variable.is_some() => {
            format!("{m} is getting the address of {}, so it can write it next.", names.variable.as_deref().unwrap_or_default())
        }
        (op, _) if is_load(op) => format!("{m} works out the address to read: {result}."),
        (op, _) if is_store(op) => format!("{m} works out the address to write: {result}."),
        _ if m == "nop" => return (Kind::Plain, "nop does nothing, on purpose.".into()),
        ("lui", Some(t)) => format!("{m} makes the number {result} for {t}."),
        ("auipc", Some(t)) => format!("{m} works out the address {result} for {t}."),
        _ if m == "li" => format!("li makes the number {result} for {}.", target.as_deref().unwrap_or("a register")),
        _ if m == "mv" => format!("mv copies {result} for {}.", target.as_deref().unwrap_or("a register")),
        _ => match calculation(snap, work, text) {
            Some(sum) if snap.view.forwards.is_empty() => {
                let kept = match (&target, rd) {
                    (Some(t), Some(r)) if r != 0 => format!(" The answer, {result}, is for {t}."),
                    _ => String::new(),
                };
                let full = format!("{m} works out {sum}{for_line}.{kept}");
                return (Kind::Plain, if full.chars().count() <= PLAIN_MAX { full } else { format!("{m} works out {result}.") });
            }
            Some(sum) => format!("{m} works out {sum}{for_line}."),
            None => format!("{m} works out {result}."),
        },
    };
    match shortcut(snap, names) {
        None => (Kind::Plain, head),
        Some((full, short)) => {
            let long = format!("{head} {full}");
            let text = if long.chars().count() <= PLAIN_MAX { long } else { format!("{head} {short}") };
            (Kind::Forward, text)
        }
    }
}

/// What the program printed, as lines that are safe to show: a tab becomes
/// spaces, and other control characters a question mark.
pub fn printed_lines(text: &str) -> Vec<String> {
    crate::run::visible(text).replace('\t', "    ").lines().map(str::to_string).collect()
}

/// "It printed 2 lines.", when it printed something.
fn printed_count(snap: &Snapshot) -> Option<String> {
    match printed_lines(&snap.printed).len() {
        0 => None,
        1 => Some("It printed 1 line.".into()),
        n => Some(format!("It printed {n} lines.")),
    }
}

/// Printed text inside a sentence: a number as it is, other text in quotes
/// and on one line.
fn quote(text: &str) -> String {
    if text.trim_start_matches('-').parse::<u64>().is_ok() {
        return text.to_string();
    }
    let lines = printed_lines(text);
    if lines.iter().all(String::is_empty) {
        return "the end of the line".into();
    }
    let whole = lines.join(" ");
    let short: String = whole.chars().take(48).collect();
    if short.len() < whole.len() { format!("\"{}...\"", short.trim_end()) } else { format!("\"{whole}\"") }
}

/// How a compiled program ended: the answer and the counts, then what cost
/// it extra cycles.
pub fn compiled_end(snap: &Snapshot) -> (String, String) {
    let stats = &snap.stats;
    let answer = crate::machine::signed(snap.registers.get(10).copied().unwrap_or(0) as u32 as u64, 32);
    let answer = match (printed_count(snap), answer) {
        (None, _) => format!("The answer is {answer}."),
        (Some(printed), 0) => printed,
        (Some(printed), _) => format!("{printed} It returned {answer}."),
    };
    let head = format!("{answer} {} instructions ran in {} cycles.", stats.instructions, snap.cycle);
    let waited = match stats.stalls {
        0 => "It never waited for memory".to_string(),
        n => format!("It waited {} for memory", if n == 1 { "one cycle".into() } else { format!("{n} cycles") }),
    };
    let guessed = match stats.mispredictions {
        0 => "guessed every branch right".to_string(),
        1 => "guessed one branch wrong".into(),
        n => format!("guessed {n} branches wrong"),
    };
    (head, format!("{waited} and {guessed}."))
}

/// The tui's sentence for this cycle. `work` is what Execute did and
/// `answer` the register to report at the end. Never empty.
pub fn plain(snap: &Snapshot, names: &Names, work: Option<&Work>, answer: Option<u8>) -> (Kind, String) {
    if let Some(halt) = &snap.halt {
        if halt.kind != "complete" {
            return (Kind::Error, format!("The program stopped: {}.", halt.message.trim_end_matches('.')));
        }
        if names.compiled {
            let (head, cost) = compiled_end(snap);
            return (Kind::Done, format!("{head} {cost}"));
        }
        let result = printed_count(snap).or_else(|| answer
            .and_then(|r| snap.registers.get(r as usize).map(|v| format!("{} is {}.", names.name(r), snap.value(*v)))))
            .unwrap_or_else(|| "The program is done.".into());
        let stats = &snap.stats;
        let ran = if stats.instructions == 1 { "1 instruction".to_string() } else { format!("{} instructions", stats.instructions) };
        let waits = if stats.stalls == 0 { "no waiting".to_string() } else { count(stats.stalls, "wait", "waits") };
        let wrong = if stats.mispredictions == 0 { String::new() } else { format!(" and {}", count(stats.mispredictions, "wrong guess", "wrong guesses")) };
        return (Kind::Done, format!("{result} {ran} ran in {} cycles, with {waits}{wrong}.", snap.cycle));
    }
    if snap.cycle == 0 {
        return (Kind::Start, "Nothing has run yet. Each step moves every instruction one stage along.".into());
    }
    if let Some((text, one)) = &names.printed {
        let who = if *one { "This ecall prints" } else { "The program just printed" };
        let what = quote(text);
        // Printed text that ends a sentence ends this one as well.
        let end = if [".\"", "!\"", "?\""].iter().any(|e| what.ends_with(e)) { "" } else { "." };
        return (Kind::Plain, format!("{who} {what}{end}"));
    }
    if !snap.view.flushed.is_empty() {
        let n = snap.view.flushed.len();
        let dropped = if n == 1 { "one instruction and fetches the right one".to_string() } else { format!("{n} instructions and fetches the right ones") };
        let jump = stage_instr(snap, "EX").map(mnemonic).filter(|m| is_jump(m));
        return (
            Kind::Flush,
            match jump {
                Some(m) => format!("{m} jumps to another line, so the processor drops {dropped}."),
                None => format!("The processor guessed the branch wrong, so it drops {dropped}."),
            },
        );
    }
    if waiting(snap) {
        let held = stage_instr(snap, "ID").map_or("The next instruction", mnemonic);
        let load = stage_instr(snap, "MEM");
        let reg = load.and_then(|t| words(t).nth(1)).and_then(reg_index).map_or_else(|| "a value".into(), |r| names.name(r));
        let load = load.map_or("the load", mnemonic);
        return (Kind::Stall, format!("{held} waits one cycle. It needs {reg}, and {load} is still reading it from memory."));
    }
    if let (Some(text), Some(work)) = (stage_instr(snap, "EX"), work) {
        return executing(snap, names, work, text);
    }
    if stage(snap, "EX").is_some_and(|s| s.state == StageState::Flush) {
        return (
            Kind::Plain,
            match (stage_instr(snap, "ID"), stage_instr(snap, "IF")) {
                (Some(next), _) => format!("Execute is empty because of the wrong turn. {} gets there next.", mnemonic(next)),
                (None, Some(next)) => format!("The processor fetches {}, the right instruction this time.", mnemonic(next)),
                _ => "The dropped instructions leave empty stages behind.".into(),
            },
        );
    }
    if let Some(text) = stage_instr(snap, "ID") {
        return (Kind::Plain, format!("The processor decodes {}: it reads what the instruction asks for.", mnemonic(text)));
    }
    if let (1, Some(text)) = (snap.cycle, stage_instr(snap, "IF")) {
        return (Kind::Plain, format!("The processor fetches {}, the first instruction.", mnemonic(text)));
    }
    let saved = snap.view.reg_writes.first().map(|w| {
        let by = stage_instr(snap, "WB").map_or("An instruction", mnemonic);
        format!("{by} saves {} in {}.", snap.value(w.after), names.name(w.reg))
    });
    let memory = stage_instr(snap, "MEM").map(mnemonic).map(|m| {
        if is_load(m) {
            format!("{m} reads memory.")
        } else if is_store(m) {
            format!("{m} writes to memory.")
        } else {
            format!("{m} passes through Memory without using it.")
        }
    });
    let text = match (saved, memory) {
        (Some(s), Some(m)) => format!("{s} {m}"),
        (Some(s), None) => s,
        (None, Some(m)) => m,
        (None, None) => match stage_instr(snap, "WB").map(mnemonic) {
            Some(m) => format!("{m} finishes. It has nothing to save in a register."),
            None => "Every instruction moves one stage along.".into(),
        },
    };
    (Kind::Plain, text)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Run `src` and collect the sentence for each cycle (1-based index).
    fn sentences(src: &str) -> Vec<(Kind, String)> {
        sentences_at(src, 32)
    }

    fn sentences_at(src: &str, xlen: u32) -> Vec<(Kind, String)> {
        let mut p = crate::machine::build(src, xlen).expect("assembles").machine;
        let mut out = vec![cycle(&p.snapshot())];
        while !p.halted() && out.len() < 200 {
            p.step_cycle();
            out.push(cycle(&p.snapshot()));
        }
        out
    }

    fn first(src: &str, kind: Kind) -> String {
        sentences(src).into_iter().find(|(k, _)| *k == kind).map(|(_, s)| s).unwrap_or_default()
    }

    #[test]
    fn stall_snapshot() {
        let src = crate::tui::samples::SAMPLES[1].source;
        assert_eq!(
            first(src, Kind::Stall),
            "lw is reading memory. add must wait one cycle because it needs x6 from lw."
        );
    }

    #[test]
    fn forward_snapshot() {
        let src = crate::tui::samples::SAMPLES[0].source;
        assert_eq!(
            first(src, Kind::Forward),
            "addi x6 needs x5 from addi x5, so it is forwarded from the EX/MEM pipeline register and nobody waits."
        );
    }

    #[test]
    fn flush_snapshot() {
        let src = "addi x1, x0, 1\nbeq x1, x1, done\naddi x2, x0, 2\naddi x3, x0, 3\ndone:\naddi x4, x0, 4\n";
        assert_eq!(
            first(src, Kind::Flush),
            "The branch was wrong (beq was guessed not taken, but it was taken), so two instructions were thrown away."
        );
    }

    #[test]
    fn plain_and_end_snapshots() {
        let all = sentences("addi x1, x0, 7\n");
        assert_eq!(all[0].1, "Nothing has happened yet. Each step moves every instruction one stage to the right.");
        assert_eq!(all[1].1, "The first instruction, addi, is fetched from memory.");
        assert_eq!(all[2].1, "addi is decoded and reads its source registers.");
        assert_eq!(all.last().unwrap(), &(Kind::Done, "addi writes x1 = 7, and the program is finished.".to_string()));
        let two = sentences("addi x1, x0, 7\naddi x2, x0, 8\n");
        assert!(two.iter().any(|(_, s)| s == "addi finishes and writes x1 = 7."), "{two:?}");
        assert_eq!(value(0x1000_0000), "0x10000000");
        assert_eq!(value(u32::MAX), "-1");
    }

    #[test]
    fn every_sentence_is_plain_and_short() {
        for sample in crate::tui::samples::SAMPLES {
            for (_, s) in sentences_at(sample.source, sample.xlen) {
                assert!(s.chars().count() <= 120, "{s}");
                assert!(s.ends_with('.'), "{s}");
                assert!(!s.contains("Some(") && !s.contains("::"), "{s}");
            }
        }
    }

    #[test]
    fn rv64_sentences_use_64_bit_values() {
        let all = sentences_at(crate::tui::samples::RV64_SAMPLE.source, 64);
        let text: Vec<&str> = all.iter().map(|(_, s)| s.as_str()).collect();
        assert!(text.contains(&"addi finishes and writes x6 = 0x0000_0100_0000_0005."), "{text:#?}");
        assert!(text.contains(&"addw finishes and writes x7 = 5."), "{text:#?}");
        assert!(text.iter().any(|s| s.starts_with("addw needs x6 from addi")), "{text:#?}");
        assert_eq!(all.last().unwrap().1, "addi writes x10 = -1, and the program is finished.");
    }

    #[test]
    fn fit_instr_never_cuts_a_token() {
        assert_eq!(fit_instr("add  x3, x2, x1", 20, true), "add x3, x2, x1");
        assert_eq!(fit_instr("add  x3, x2, x1", 12, true), "add x3,x2,x1");
        assert_eq!(fit_instr("add  x3, x2, x1", 11, true), "add x3,x2…");
        assert_eq!(fit_instr("add  x3, x2, x1", 8, true), "add x3…");
        assert_eq!(fit_instr("add  x3, x2, x1", 6, true), "add…");
        assert_eq!(fit_instr("lw   x1, 0(x2)", 9, false), "lw x1~");
        assert_eq!(fit_instr("ecall", 5, true), "ecall");
        assert_eq!(fit_instr("ecall", 3, true), "ec…");
    }

    #[test]
    fn abi_names_become_x_names() {
        assert_eq!(x_name("ra"), "x1");
        assert_eq!(x_name("t0"), "x5");
        assert_eq!(x_name("x7"), "x7");
        assert_eq!(x_name("fp"), "x8");
    }

    #[test]
    fn same_mnemonics_are_named_by_their_first_operand() {
        let all = sentences("addi x5, x0, 6\naddi x6, x0, 7\naddi x7, x5, 1\n");
        let text: Vec<&str> = all.iter().map(|(_, s)| s.as_str()).collect();
        assert!(text.contains(&"addi x5 is decoded and reads its source registers."), "{text:#?}");
        assert!(text.iter().any(|s| s.starts_with("addi x7 needs x5 from addi x5")), "{text:#?}");
        // same first operand too: the full instructions
        let lp = sentences("addi x6, x0, 0\naddi x6, x6, 1\n");
        assert!(lp.iter().any(|(_, s)| s.starts_with("addi x6, x6, 1 needs x6 from addi x6, x0, 0")), "{lp:#?}");
        // two values from two instructions: each source is named
        let two = sentences("addi x5, x0, 10\naddi x6, x0, 0\nadd x6, x6, x5\n");
        assert!(two.iter().any(|(_, s)| s == "add needs x6 from addi x6 and x5 from addi x5, so both are forwarded from pipeline registers and nobody waits."), "{two:#?}");
        // one addi alone keeps the short name
        assert_eq!(sentences("addi x5, x0, 7\n")[2].1, "addi is decoded and reads its source registers.");
    }

    #[test]
    fn each_gloss_is_given_once_where_the_term_first_appears() {
        let said: Vec<String> = vec![
            "a plain cycle.".into(),
            "it is forwarded from the EX/MEM pipeline register and nobody waits.".into(),
            "it is forwarded again.".into(),
            "add must wait one cycle.".into(),
        ];
        let g = first_use_glosses(&said);
        assert!(g[0].is_empty() && g[2].is_empty());
        assert_eq!(g[1], vec![GLOSSARY[0].1, GLOSSARY[1].1]);
        assert_eq!(g[3], vec![GLOSSARY[2].1]);
        for (_, gloss) in GLOSSARY {
            assert!(gloss.chars().count() <= 120 && gloss.ends_with('.'), "{gloss}");
        }
    }
}
