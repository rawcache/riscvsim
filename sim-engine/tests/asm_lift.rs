//! Run U1: the assembly-to-C lifter. Every complete lift is compiled back
//! with `c_to_asm` and run against the original on the simulator.

use sim_engine::{assemble, c_to_asm, lift_to_c, LiftOptions, Pipeline, DATA_BASE};

struct Run {
    a0: u32,
    halt_complete: bool,
    data: Vec<u8>,
}

fn run(src: &str) -> Run {
    let prog = assemble(src).unwrap_or_else(|e| panic!("assemble failed: {}", e[0].message));
    let mut p = Pipeline::new(prog);
    p.run(sim_engine::DEFAULT_MAX_CYCLES);
    let snap = p.snapshot();
    let halt_complete = snap.halt.as_ref().map_or(false, |h| h.kind == "complete");
    Run { a0: p.registers()[10], halt_complete, data: p.read_memory(DATA_BASE, 256) }
}

/// Lift, compile back, run both; returns the lifted C.
fn round_trip(name: &str, asm: &str) -> String {
    let lifted = lift_to_c(asm, &LiftOptions::default()).unwrap_or_else(|e| panic!("{name}: lift error {e}"));
    assert!(lifted.complete, "{name}: not complete: {:?}\n{}", lifted.warnings, lifted.c);
    let back = c_to_asm(&lifted.c).unwrap_or_else(|e| panic!("{name}: lifted C does not compile: line {}: {}\n{}", e.line, e.message, lifted.c));
    let (a, b) = (run(asm), run(&back));
    assert!(a.halt_complete && b.halt_complete, "{name}: a run did not complete");
    assert_eq!(a.a0, b.a0, "{name}: a0 differs\n{}", lifted.c);
    assert_eq!(a.data, b.data, "{name}: data memory differs");
    check_line_map(name, asm, &lifted);
    lifted.c
}

fn check_line_map(name: &str, asm: &str, r: &sim_engine::LiftResult) {
    let c_lines = r.c.lines().count();
    let asm_lines = asm.lines().count() as u32;
    assert_eq!(r.line_map.len(), c_lines, "{name}: line map must cover every C line");
    for (k, m) in r.line_map.iter().enumerate() {
        assert_eq!(m.c_line as usize, k + 1);
        assert!(!m.asm_lines.is_empty(), "{name}: C line {} maps to no assembly\n{}", k + 1, r.c);
        for &l in &m.asm_lines {
            assert!(l >= 1 && l <= asm_lines, "{name}: C line {} maps to missing asm line {l}", k + 1);
            let text = asm.lines().nth(l as usize - 1).unwrap().trim();
            assert!(!text.is_empty() && !text.starts_with('#'), "{name}: C line {} maps to a blank or comment line {l}", k + 1);
        }
    }
}

fn homepage() -> Vec<(String, String)> {
    let text = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/lift_corpus.json")).unwrap();
    let corpus: Corpus = serde_json::from_str(&text).unwrap();
    corpus
        .programs
        .into_iter()
        .filter(|e| e.source == "homepage")
        .map(|e| {
            let label = match e.id.as_str() {
                "homepage:arith" => "Arithmetic",
                "homepage:loop" => "Loop",
                _ => "Function call",
            };
            (label.to_string(), e.asm.unwrap()[0].clone())
        })
        .collect()
}

#[test]
fn homepage_examples_round_trip_and_read_like_c() {
    let ex = homepage();
    assert_eq!(ex.iter().map(|e| e.0.as_str()).collect::<Vec<_>>(), ["Arithmetic", "Loop", "Function call"]);
    let arith = round_trip("Arithmetic", &ex[0].1);
    assert_eq!(arith, "int main() {\n    int a = 7;\n    int b = 5;\n    return a + b;\n}\n");
    let lp = round_trip("Loop", &ex[1].1);
    assert_eq!(lp, "int main() {\n    int n = 5;\n    while (n < 40) {\n        n += n;\n    }\n    return n;\n}\n");
    let call = round_trip("Function call", &ex[2].1);
    assert_eq!(call, "int dbl(int x) {\n    return x + x;\n}\n\nint main() {\n    int tmp1 = dbl(21);\n    return tmp1;\n}\n");
}

#[test]
fn hand_written_if_else_and_do_while_round_trip() {
    // if/else on a signed compare, then a do/while countdown; registers only, no stack.
    let src = "li t0, -3\nli t1, 4\nblt t0, t1, less\nli a0, 1\nj join\nless:\nli a0, 2\njoin:\nli t2, 5\nloop:\nadd a0, a0, t2\naddi t2, t2, -1\nbnez t2, loop\necall\n";
    round_trip("if-else-do-while", src);
}

#[test]
fn computed_jump_is_kept_as_assembly_with_a_warning() {
    let src = "la t0, target\njr t0\ntarget:\nli a0, 1\necall\n";
    let r = lift_to_c(src, &LiftOptions::default()).unwrap();
    assert!(!r.complete);
    assert!(!r.warnings.is_empty());
    assert!(r.c.starts_with("/*"), "{}", r.c);
}

// ───────────────────────── focused PART C paths ─────────────────────────

#[test]
fn translator_for_loop_lifts_back_to_a_for_loop() {
    let asm = c_to_asm("int main() { int s = 0; for (int i = 0; i < 5; i += 1) { s += i; } return s; }").unwrap();
    let c = round_trip("for", &asm);
    assert!(c.contains("for (int i = 0; i < 5; i += 1) {"), "{c}");
    assert!(c.contains("s += i;"), "{c}");
}

#[test]
fn register_used_only_as_unsigned_becomes_an_unsigned_local() {
    let src = "li t0, -8\nli a0, 0\nloop:\naddi a0, a0, 1\nsrli t0, t0, 1\nbnez t0, loop\necall\n";
    let c = round_trip("unsigned", src);
    assert!(c.contains("unsigned t0 = "), "{c}");
    assert!(c.contains("t0 = t0 >> 1;") || c.contains("t0 >>= 1;") || c.contains("t0 = t0 >> 1"), "{c}");
    assert!(!c.contains("(unsigned)"), "a typed local needs no casts:\n{c}");
}

#[test]
fn data_segment_becomes_globals_with_indexing() {
    let src = ".data\nvals: .word 3, 4, 5\nflag: .byte 1, 2, 3\n.text\nla t0, vals\nlw t1, 4(t0)\nlw t2, 8(t0)\nadd a0, t1, t2\nsw a0, 0(t0)\nla t3, flag\nlbu t4, 2(t3)\nadd a0, a0, t4\necall\n";
    let c = round_trip("data", src);
    assert!(c.contains("int vals[3] = {3, 4, 5};"), "{c}");
    assert!(c.contains("unsigned char flag[3] = {1, 2, 3};"), "{c}");
    assert!(c.contains("vals[0] = vals[1] + vals[2];"), "{c}");
    assert!(c.contains("flag[2]"), "{c}");
}

#[test]
fn running_off_the_end_ends_the_program() {
    let c = round_trip("falls-off", "li a0, 4\naddi a0, a0, 3\n");
    assert_eq!(c, "int main() {\n    return 4 + 3;\n}\n".replace("4 + 3", "7"));
}

// ───────────────────────── PART D: the corpus ─────────────────────────

#[derive(serde::Deserialize)]
struct Corpus {
    problems_without_reference: usize,
    programs: Vec<Entry>,
}

#[derive(serde::Deserialize)]
struct Entry {
    id: String,
    source: String,
    interface: String,
    asm: Option<Vec<String>>,
    c: Option<String>,
    mem: Vec<(u32, u32)>,
}

struct Outcome {
    halt: Option<&'static str>,
    a0: u32,
    mem: Vec<Vec<u8>>,
}

fn outcome(src: &str, regions: &[(u32, u32)]) -> Outcome {
    let prog = assemble(src).unwrap_or_else(|e| panic!("assemble failed: line {}: {}", e[0].line, e[0].message));
    let mut p = Pipeline::new(prog);
    p.run(sim_engine::DEFAULT_MAX_CYCLES);
    let halt = p.snapshot().halt.map(|h| h.kind);
    Outcome { halt, a0: p.registers()[10], mem: regions.iter().map(|&(a, n)| p.read_memory(a, n as usize)).collect() }
}

#[test]
fn corpus_round_trips() {
    let text = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/lift_corpus.json")).unwrap();
    let mut corpus: Corpus = serde_json::from_str(&text).unwrap();
    // Site solutions live outside the published crate; run them when this checkout has them.
    let private = concat!(env!("CARGO_MANIFEST_DIR"), "/../private-content/lift-corpus/corpus.json");
    if let Ok(text) = std::fs::read_to_string(private) {
        let extra: Corpus = serde_json::from_str(&text).unwrap();
        corpus.problems_without_reference += extra.problems_without_reference;
        corpus.programs.extend(extra.programs);
    }
    let mut by_source: std::collections::BTreeMap<String, [usize; 6]> = Default::default();
    let mut incomplete: Vec<String> = Vec::new();
    let mut failures: Vec<String> = Vec::new();
    let (mut total, mut complete, mut matched, mut compile_only, mut skipped_c, mut no_halt) = (0, 0, 0, 0, 0, 0);
    for e in &corpus.programs {
        let programs: Vec<String> = match (&e.asm, &e.c) {
            (Some(a), _) => a.clone(),
            (None, Some(c)) => match c_to_asm(c) {
                Ok(a) => vec![a],
                Err(_) => {
                    skipped_c += 1;
                    continue;
                }
            },
            _ => continue,
        };
        total += 1;
        let row = by_source.entry(e.source.clone()).or_default();
        row[0] += 1;
        let mut entry_complete = true;
        let mut entry_ok = true;
        let mut entry_compared = true;
        for (k, asm) in programs.iter().enumerate() {
            let name = format!("{} (case {})", e.id, k + 1);
            let lifted = match lift_to_c(asm, &LiftOptions::default()) {
                Ok(l) => l,
                Err(err) => {
                    failures.push(format!("{name}: lift error {err}"));
                    entry_ok = false;
                    break;
                }
            };
            if !lifted.complete {
                entry_complete = false;
                let w = lifted.warnings.first().map(|w| format!("line {}: {}", w.asm_line, w.message)).unwrap_or_default();
                incomplete.push(format!("{}: {w}", e.id));
                break;
            }
            let back = match c_to_asm(&lifted.c) {
                Ok(b) => b,
                Err(err) => {
                    failures.push(format!("{name}: lifted C does not compile (line {}: {})\n{}", err.line, err.message, lifted.c));
                    entry_ok = false;
                    break;
                }
            };
            let lm = std::panic::catch_unwind(|| check_line_map(&name, asm, &lifted));
            if lm.is_err() {
                failures.push(format!("{name}: line map"));
                entry_ok = false;
                break;
            }
            if e.interface != "a0" {
                continue;
            }
            let data_len = assemble(asm).map(|p| p.data.len() as u32).unwrap_or(0);
            let mut regions = e.mem.clone();
            if data_len > 0 {
                regions.push((DATA_BASE, data_len));
            }
            let (a, b) = (outcome(asm, &regions), outcome(&back, &regions));
            if a.halt.is_none() {
                entry_compared = false;
                continue;
            }
            if a.halt != b.halt || a.a0 != b.a0 || a.mem != b.mem {
                failures.push(format!(
                    "{name}: round trip differs (halt {:?}/{:?}, a0 {}/{})\n{}",
                    a.halt, b.halt, a.a0 as i32, b.a0 as i32, lifted.c
                ));
                entry_ok = false;
                break;
            }
        }
        if !entry_complete || !entry_ok {
            continue;
        }
        complete += 1;
        row[1] += 1;
        if e.interface != "a0" {
            compile_only += 1;
            row[3] += 1;
        } else if !entry_compared {
            no_halt += 1;
            row[4] += 1;
        } else {
            matched += 1;
            row[2] += 1;
        }
    }
    println!("corpus: {total} programs ({skipped_c} C fixtures rejected by the RV32 C translator, {} public problems without a reference solution skipped)", corpus.problems_without_reference);
    println!("lifted completely: {complete}; round-trips matched: {matched}; compile-checked only (register interface): {compile_only}; original never halts: {no_halt}");
    for (s, r) in &by_source {
        println!("  {s}: {} programs, {} complete, {} matched, {} compile-checked only", r[0], r[1], r[2], r[3]);
    }
    println!("not lifted completely ({}):", incomplete.len());
    for i in &incomplete {
        println!("  {i}");
    }
    assert!(failures.is_empty(), "{} failures:\n{}", failures.len(), failures.join("\n\n"));
}

// ───────────────────────── Run U2: simulator outputs ─────────────────────────

/// The simulator's default sample: no main, every register is a visible result.
const SIM_SAMPLE: &str = "addi t0, zero, 5\naddi t1, t0, 3\nadd t2, t1, t0\n";

fn body_lines(c: &str) -> Vec<&str> {
    c.lines().map(str::trim).filter(|l| !l.is_empty()).collect()
}

#[test]
fn simulator_mode_keeps_every_register_write_in_order() {
    let r = lift_to_c(SIM_SAMPLE, &LiftOptions::simulator()).unwrap();
    assert!(r.complete, "{}", r.c);
    assert_eq!(
        body_lines(&r.c),
        ["int main() {", "int t0 = 5;", "int t1 = t0 + 3;", "int t2 = t1 + t0;", "/* registers left set: t0, t1, t2 */", "return 0;", "}"],
        "{}",
        r.c
    );
    // Each assignment maps back to the instruction that wrote the register.
    let line_of = |text: &str| {
        let k = r.c.lines().position(|l| l.trim() == text).unwrap() as u32 + 1;
        r.line_map.iter().find(|m| m.c_line == k).unwrap().asm_lines.clone()
    };
    assert_eq!(line_of("int t0 = 5;"), [1]);
    assert_eq!(line_of("int t1 = t0 + 3;"), [2]);
    assert_eq!(line_of("int t2 = t1 + t0;"), [3]);
    // Still C the translator accepts.
    c_to_asm(&r.c).unwrap_or_else(|e| panic!("line {}: {}\n{}", e.line, e.message, r.c));
}

#[test]
fn simulator_mode_keeps_a_lone_write_and_returns_a0_when_written() {
    let r = lift_to_c("addi t2, zero, 9\n", &LiftOptions::simulator()).unwrap();
    assert_eq!(body_lines(&r.c), ["int main() {", "int t2 = 9;", "/* registers left set: t2 */", "return 0;", "}"], "{}", r.c);
    let r = lift_to_c("add t0, t1, a0\naddi a0, t0, 1\necall\n", &LiftOptions::simulator()).unwrap();
    let lines = body_lines(&r.c);
    assert!(lines.contains(&"int t0 = t1 + a0;") && lines.contains(&"a0 = t0 + 1;"), "{}", r.c);
    assert_eq!(lines[lines.len() - 3..], ["/* registers left set: t0, a0 */", "return a0;", "}"], "{}", r.c);
}

#[test]
fn starting_zeros_are_declared_once_never_reassigned() {
    for opts in [LiftOptions::default(), LiftOptions::simulator()] {
        for src in [SIM_SAMPLE, "add t0, t1, a0\naddi a0, t0, 1\necall\n"] {
            let c = lift_to_c(src, &opts).unwrap().c;
            let lines = body_lines(&c);
            for w in lines.windows(2) {
                if let Some(decl) = w[0].strip_prefix("int ") {
                    assert_ne!(decl, w[1], "redundant assignment after its declaration\n{c}");
                }
            }
            for n in ["a0", "t0", "t1"] {
                let decl = format!("int {n} = 0;");
                let again = format!("{n} = 0;");
                assert!(!(lines.contains(&decl.as_str()) && lines.contains(&again.as_str())), "{c}");
            }
        }
    }
    // a0-only mode: the sample's registers are dead, so main only returns.
    let c = lift_to_c(SIM_SAMPLE, &LiftOptions::default()).unwrap().c;
    assert_eq!(body_lines(&c), ["int main() {", "int a0 = 0;", "return a0;", "}"], "{c}");
}

#[test]
fn a_main_that_returns_keeps_the_return_value_convention() {
    // The corpus and the round trip use a0-only mode; Auto picks it too when main returns.
    assert_eq!(LiftOptions::default().outputs, sim_engine::Outputs::ReturnValue);
    let asm = c_to_asm("int main() { int a = 7; int b = 5; return a + b; }").unwrap();
    let auto = lift_to_c(&asm, &LiftOptions::simulator()).unwrap();
    assert_eq!(auto.c, lift_to_c(&asm, &LiftOptions::default()).unwrap().c);
    assert!(!auto.c.contains("registers left set"), "{}", auto.c);
    // A main label that never returns is a simulator program.
    let r = lift_to_c("main:\naddi t0, zero, 4\necall\n", &LiftOptions::simulator()).unwrap();
    assert!(r.c.contains("int t0 = 4;") && r.c.contains("/* registers left set: t0 */"), "{}", r.c);
}
