//! Programs that do not print run exactly as they did before `ecall` could
//! print. `fixtures/lift_corpus_timing.txt` was recorded with the engine
//! from before that change, for every program in `lift_corpus.json`: its
//! cycles, instructions, stalls, flushes, branches, wrong guesses, and a
//! hash of how it ended, its registers and its memory.
//!
//! Record again (only for an intended change) with
//! `CORPUS_TIMING_UPDATE=1 cargo test --offline --test corpus_timing`.

use sim_engine::{assemble, assemble64, c_to_asm, c_to_asm64, rv32_to_rv64, Pipeline, Pipeline64, DATA_BASE};
use std::fmt::Write as _;

const LIMIT: u64 = 20_000;
const STACK: u32 = 0x7fff_f000;

fn hash(text: &str) -> u64 {
    text.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3))
}

macro_rules! run {
    ($pipeline:expr) => {{
        let mut p = $pipeline;
        p.run(LIMIT);
        let snap = p.snapshot();
        let s = snap.stats;
        let memory = [p.read_memory(DATA_BASE.into(), 4096), p.read_memory(STACK.into(), 4096)];
        let end = format!("{:?} {} {:?} {:?}", snap.halt.map(|h| (h.kind, h.message)), snap.pc, snap.registers, memory);
        format!("{} {} {} {} {} {} {:016x}", s.cycles, s.instructions, s.stalls, s.flushes, s.branches, s.mispredictions, hash(&end))
    }};
}

#[test]
fn programs_that_do_not_print_keep_their_cycle_counts() {
    let folder = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/");
    let corpus: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(format!("{folder}lift_corpus.json")).unwrap()).unwrap();
    let programs = corpus["programs"].as_array().unwrap();
    let (mut report, mut ran, mut ran64) = (String::new(), 0, 0);
    for program in programs {
        // Most programs are C, which the engine compiles at either width.
        let (narrow, wide) = match (program["c"].as_str(), program["asm"][0].as_str()) {
            (Some(c), _) => (c_to_asm(c).ok(), c_to_asm64(c).ok()),
            (_, Some(asm)) => (Some(asm.to_string()), rv32_to_rv64(asm).ok()),
            _ => panic!("no program in {program}"),
        };
        let narrow = narrow.and_then(|asm| assemble(&asm).ok()).map_or_else(|| "refused".into(), |p| run!(Pipeline::new(p)));
        let wide = wide.and_then(|asm| assemble64(&asm).ok()).map_or_else(|| "refused".into(), |p| run!(Pipeline64::new(p)));
        ran += u32::from(narrow != "refused");
        ran64 += u32::from(wide != "refused");
        writeln!(report, "{} | {narrow} | {wide}", program["id"].as_str().unwrap()).unwrap();
    }
    let path = format!("{folder}lift_corpus_timing.txt");
    if std::env::var_os("CORPUS_TIMING_UPDATE").is_some() {
        std::fs::write(&path, &report).unwrap();
    }
    let before = std::fs::read_to_string(&path).unwrap();
    println!("{} programs, {ran} runs on RV32 and {ran64} on RV64", programs.len());
    assert_eq!(before.lines().count(), report.lines().count());
    for (before, now) in before.lines().zip(report.lines()) {
        // A program that was refused then may compile now (`#include
        // <stdio.h>` does). One that ran must run the same.
        for (before, now) in before.split(" | ").zip(now.split(" | ")) {
            assert!(before == "refused" || before == now, "{before}\n{now}");
        }
    }
    assert!(ran > 0 && ran64 > 0);
}
