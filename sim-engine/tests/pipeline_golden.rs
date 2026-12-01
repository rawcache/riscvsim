//! Golden parity + serialization tests for the 5-stage pipelines.
//!
//! Every program in `tests/pipeline_corpus/` (the programs used by the
//! pipeline unit tests), the shared RV32/RV64 samples, and a set of seeded
//! generator programs are stepped cycle by cycle through both pipelines.
//!
//! Two golden files per program live in `tests/pipeline_golden/`:
//!
//! * `<name>.trace` — architectural/timing trace (cycle, pc, stats incl.
//!   stalls/flushes, a hash of all registers and of the data + stack memory
//!   windows each cycle; full registers and memory hashes at the end).
//! * `<name>.snap`  — an FNV-1a hash of the byte-exact snapshot JSON for each
//!   cycle with every `"latch"` member removed, plus the full latch-stripped
//!   JSON of the final snapshot (readable diff on failure).
//!
//! Both were recorded with the engine *before* per-stage latch contents were
//! added; the latch field is the only permitted difference, so these goldens
//! did not need to change when it was introduced (reason: `latch` is stripped
//! before comparison, so the recorded bytes are exactly the pre-latch output).
//!
//! Regenerate (only for an intentional behavior change) with
//! `PIPELINE_GOLDEN_UPDATE=1 cargo test --offline --test pipeline_golden`.

mod support;

use sim_engine::assembler64::DATA_BASE64;
use sim_engine::pipeline64::STACK_TOP64;
use sim_engine::{assemble, assemble64, Pipeline, Pipeline64, DATA_BASE, STACK_TOP};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

const MAX_CYCLES: u64 = 3_000;
const MEM_WINDOW: usize = 512;
const FINAL_WINDOW: usize = 4096;

fn fnv(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in bytes {
        h ^= *b as u64;
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h
}

/// Remove every `,"latch":<object>` member from serialized snapshot JSON.
/// `latch` is always the last member of a stage object, so what remains is
/// byte-for-byte the pre-latch serialization.
pub fn strip_latch(json: &str) -> String {
    const KEY: &str = ",\"latch\":";
    let mut out = String::with_capacity(json.len());
    let mut rest = json;
    while let Some(pos) = rest.find(KEY) {
        out.push_str(&rest[..pos]);
        let value = &rest[pos + KEY.len()..];
        rest = &value[json_value_len(value)..];
    }
    out.push_str(rest);
    out
}

/// Length in bytes of the JSON value at the start of `s`.
fn json_value_len(s: &str) -> usize {
    let bytes = s.as_bytes();
    let (mut depth, mut in_str, mut esc) = (0i32, false, false);
    for (i, &c) in bytes.iter().enumerate() {
        if in_str {
            match (esc, c) {
                (true, _) => esc = false,
                (false, b'\\') => esc = true,
                (false, b'"') => in_str = false,
                _ => {}
            }
            continue;
        }
        match c {
            b'"' => in_str = true,
            b'{' | b'[' => depth += 1,
            b'}' | b']' => {
                depth -= 1;
                if depth == 0 {
                    return i + 1;
                }
            }
            b',' if depth == 0 => return i,
            _ => {}
        }
    }
    s.len()
}

struct Case {
    name: String,
    xlen: u32,
    src: String,
}

fn corpus_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/pipeline_corpus")
}

fn golden_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/pipeline_golden")
}

fn corpus() -> Vec<Case> {
    let mut cases = Vec::new();
    let mut files: Vec<_> = std::fs::read_dir(corpus_dir())
        .expect("corpus dir")
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "s"))
        .collect();
    files.sort();
    for path in files {
        let stem = path.file_stem().unwrap().to_string_lossy().to_string();
        let xlen = if stem.ends_with(".rv64") { 64 } else { 32 };
        cases.push(Case {
            name: stem,
            xlen,
            src: std::fs::read_to_string(&path).unwrap(),
        });
    }
    cases.push(Case { name: "sample.rv32".into(), xlen: 32, src: support::ASM32_SAMPLE.into() });
    cases.push(Case { name: "sample.rv64".into(), xlen: 64, src: support::ASM64_SAMPLE.into() });
    for xlen in [32u32, 64] {
        for seed in 1..=12u64 {
            let mut rng = support::Rng::new(seed * 7919 + xlen as u64);
            let mut generator = support::programs::Generator::new(&mut rng, xlen);
            generator.allow_faults = seed > 9;
            cases.push(Case {
                name: format!("gen{seed:02}.rv{xlen}"),
                xlen,
                src: generator.program(),
            });
        }
    }
    cases
}

/// (trace, snap) golden text for one case, or None if it does not assemble.
fn record(case: &Case) -> Option<(String, String)> {
    let mut trace = String::new();
    let mut snap = String::new();
    macro_rules! drive {
        ($p:expr, $data:expr, $stack:expr, $w:ty) => {{
            let mut p = $p;
            let mut last = String::new();
            while !p.halted() && p.stats().cycles < MAX_CYCLES {
                p.step_cycle();
                let s = p.snapshot();
                let st = s.stats;
                let mut mem = p.read_memory($data, MEM_WINDOW);
                mem.extend(p.read_memory($stack - MEM_WINDOW as $w, MEM_WINDOW + 8));
                let regs: Vec<u8> = p.registers().iter().flat_map(|r| r.to_le_bytes()).collect();
                writeln!(
                    trace,
                    "{} pc={:x} halted={} cyc={} ins={} stall={} flush={} br={} mis={} regs={:016x} mem={:016x}",
                    s.cycle, s.pc, s.halted, st.cycles, st.instructions, st.stalls, st.flushes,
                    st.branches, st.mispredictions, fnv(&regs), fnv(&mem)
                )
                .unwrap();
                let json = strip_latch(&serde_json::to_string(&s).unwrap());
                writeln!(snap, "{} {:016x}", s.cycle, fnv(json.as_bytes())).unwrap();
                last = json;
            }
            writeln!(trace, "final regs={:?}", p.registers()).unwrap();
            writeln!(
                trace,
                "final data={:016x} stack={:016x}",
                fnv(&p.read_memory($data, FINAL_WINDOW)),
                fnv(&p.read_memory($stack - FINAL_WINDOW as $w, FINAL_WINDOW + 8))
            )
            .unwrap();
            writeln!(snap, "final {last}").unwrap();
        }};
    }
    if case.xlen == 32 {
        let program = assemble(&case.src).ok()?;
        drive!(Pipeline::new(program), DATA_BASE, STACK_TOP, u32);
    } else {
        let program = assemble64(&case.src).ok()?;
        drive!(Pipeline64::new(program), DATA_BASE64, STACK_TOP64, u64);
    }
    Some((trace, snap))
}

fn check(kind: &str, pick: fn((String, String)) -> String) {
    let update = std::env::var_os("PIPELINE_GOLDEN_UPDATE").is_some();
    let dir = golden_dir();
    if update {
        std::fs::create_dir_all(&dir).unwrap();
    }
    let mut checked = 0;
    let mut failures = Vec::new();
    for case in corpus() {
        let path = dir.join(format!("{}.{kind}", case.name));
        let Some(got) = record(&case).map(pick) else {
            assert!(!path.exists(), "{}: golden exists but program no longer assembles", case.name);
            continue;
        };
        if update {
            std::fs::write(&path, &got).unwrap();
        } else {
            let want = std::fs::read_to_string(&path)
                .unwrap_or_else(|_| panic!("missing golden {}", path.display()));
            if want != got {
                let line = want
                    .lines()
                    .zip(got.lines())
                    .position(|(a, b)| a != b)
                    .unwrap_or(want.lines().count().min(got.lines().count()));
                failures.push(format!("{} differs at line {}", path.display(), line + 1));
            }
        }
        checked += 1;
    }
    assert!(checked >= 60, "corpus unexpectedly small: {checked}");
    assert!(failures.is_empty(), "golden mismatches:\n{}", failures.join("\n"));
}

/// (1) Parity: cycles, stalls, flushes, registers and memory are identical
/// to the pre-latch engine for every program, in both pipelines.
#[test]
fn trace_parity_with_pre_latch_engine() {
    check("trace", |(t, _)| t);
}

/// (2) Serialization: with `latch` stripped, every snapshot of every cycle
/// is byte-identical to the pre-latch golden output.
#[test]
fn snapshot_json_minus_latch_matches_golden() {
    check("snap", |(_, s)| s);
}

#[test]
fn strip_latch_removes_only_latch_members() {
    let s = r#"{"stages":[{"name":"ID","line":3,"latch":{"kind":"id","rs1":1,"x":"a,}b"}},{"name":"EX"}],"pc":4}"#;
    assert_eq!(strip_latch(s), r#"{"stages":[{"name":"ID","line":3},{"name":"EX"}],"pc":4}"#);
}
