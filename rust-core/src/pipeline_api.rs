//! WASM bindings for the shared 5-stage pipeline engine (sim-engine crate).
//!
//! This module is additive: the original single-cycle `Simulator` export in
//! lib.rs is untouched and still backs the older pages. The rebuilt
//! /simulator/ page and the `riscvsim` CLI both run on sim-engine, so the
//! browser and terminal execute the exact same pipeline.

use sim_engine::pipeline64::{HaltInfo, LogLine, MemAccess, StageLatch, StageState, Stats};
use sim_engine::{
    assemble, assemble64, AsmError64, Op64, Pipeline, Pipeline64, Snapshot64, DEFAULT_MAX_CYCLES,
};
use wasm_bindgen::prelude::*;

fn to_js<T: serde::Serialize>(value: &T) -> Result<JsValue, JsValue> {
    serde_wasm_bindgen::to_value(value)
        .map_err(|e| JsValue::from_str(&format!("serialization failed: {e}")))
}

#[wasm_bindgen]
pub struct PipelineSim {
    pipeline: Pipeline,
}

/// RV64IM counterpart to `PipelineSim`. The RV32 export remains the default
/// and retains its existing API and value widths.
#[wasm_bindgen]
pub struct PipelineSim64 {
    pipeline: Pipeline64,
}

/// Assemble a program. On success returns a PipelineSim ready to step;
/// on failure returns a JS array of `{ line, message }` errors.
#[wasm_bindgen]
pub fn assemble_pipeline(source: &str) -> Result<PipelineSim, JsValue> {
    match assemble(source) {
        Ok(program) => Ok(PipelineSim {
            pipeline: Pipeline::new(program),
        }),
        Err(errors) => Err(to_js(&errors)?),
    }
}

/// Assemble an RV64IM program. This is a separate entry point so existing
/// callers of `assemble_pipeline` continue to select RV32IM implicitly.
///
/// On failure this throws `{ ok: false, output: null, line, message, errors }`
/// (the `{ ok, output, line, message }` shape the translate API uses), where
/// `line`/`message` describe the first error and `errors` lists them all.
#[wasm_bindgen]
pub fn assemble_pipeline64(source: &str) -> Result<PipelineSim64, JsValue> {
    match assemble64(source) {
        Ok(program) => Ok(PipelineSim64 {
            pipeline: Pipeline64::new(program),
        }),
        Err(errors) => Err(to_js(&Rv64AssembleError::from_errors(errors))?),
    }
}

/// Assemble and run an RV64IM program to completion in one call, returning
/// `{ ok, output, line, message, registers, pc, cycles, printed }`. Every 64-bit value
/// (`registers`, `pc`) is a `0x`-prefixed 16-digit hex string so it never
/// passes through a JS Number.
#[wasm_bindgen]
pub fn run_rv64(source: &str, max_cycles: Option<u32>) -> Result<JsValue, JsValue> {
    to_js(&run_rv64_result(
        source,
        max_cycles.map(u64::from).unwrap_or(DEFAULT_MAX_CYCLES),
    ))
}

#[wasm_bindgen]
impl PipelineSim {
    pub fn step_cycle(&mut self) {
        self.pipeline.step_cycle();
    }

    /// Step up to `cycles` cycles (stops early on halt). Used for fast run.
    pub fn step_cycles(&mut self, cycles: u32) {
        for _ in 0..cycles {
            if self.pipeline.halted() {
                break;
            }
            self.pipeline.step_cycle();
        }
    }

    /// Run to completion with the safety cycle cap.
    pub fn run_to_completion(&mut self, max_cycles: Option<u32>) {
        self.pipeline
            .run(max_cycles.map(u64::from).unwrap_or(DEFAULT_MAX_CYCLES));
    }

    pub fn step_back(&mut self) -> bool {
        self.pipeline.step_back()
    }

    pub fn reset(&mut self) {
        self.pipeline.reset();
    }

    pub fn halted(&self) -> bool {
        self.pipeline.halted()
    }

    /// Full per-cycle snapshot (stages, forwards, stalls, flushes,
    /// predictor, registers, stats, log) as a JS object.
    pub fn snapshot(&self) -> Result<JsValue, JsValue> {
        to_js(&self.pipeline.snapshot())
    }

    /// The assembled program listing: [{ addr, text, line }].
    pub fn listing(&self) -> Result<JsValue, JsValue> {
        let listing: Vec<_> = self
            .pipeline
            .program()
            .instrs
            .iter()
            .map(|i| ListingEntry {
                addr: i.addr,
                text: i.text.clone(),
                line: i.line,
            })
            .collect();
        to_js(&listing)
    }

    pub fn read_memory(&self, addr: u32, len: usize) -> Box<[u8]> {
        self.pipeline
            .read_memory(addr, len.min(4096))
            .into_boxed_slice()
    }
}

#[wasm_bindgen]
impl PipelineSim64 {
    pub fn step_cycle(&mut self) {
        self.pipeline.step_cycle();
    }

    pub fn step_cycles(&mut self, cycles: u32) {
        for _ in 0..cycles {
            if self.pipeline.halted() {
                break;
            }
            self.pipeline.step_cycle();
        }
    }

    pub fn run_to_completion(&mut self, max_cycles: Option<u32>) {
        self.pipeline
            .run(max_cycles.map(u64::from).unwrap_or(DEFAULT_MAX_CYCLES));
    }

    pub fn step_back(&mut self) -> bool {
        self.pipeline.step_back()
    }

    pub fn reset(&mut self) {
        self.pipeline.reset();
    }

    pub fn halted(&self) -> bool {
        self.pipeline.halted()
    }

    /// Same shape as `PipelineSim::snapshot`, except every register, PC,
    /// address and forwarded value is a `0x`-prefixed 16-digit hex string.
    pub fn snapshot(&self) -> Result<JsValue, JsValue> {
        to_js(&JsSnapshot64::from(&self.pipeline.snapshot()))
    }

    /// `[{ addr, text, line }]` with `addr` as a 16-digit hex string.
    pub fn listing(&self) -> Result<JsValue, JsValue> {
        let listing: Vec<_> = self
            .pipeline
            .program()
            .instrs
            .iter()
            .map(|i| ListingEntry64 {
                addr: hex64(i.addr),
                text: i.text.clone(),
                line: i.line,
            })
            .collect();
        to_js(&listing)
    }

    /// `addr` is a u64, so JS passes it as a BigInt.
    pub fn read_memory(&self, addr: u64, len: usize) -> Box<[u8]> {
        self.pipeline
            .read_memory(addr, len.min(4096))
            .into_boxed_slice()
    }
}

#[derive(serde::Serialize)]
struct ListingEntry {
    addr: u32,
    text: String,
    line: usize,
}

#[derive(serde::Serialize)]
struct ListingEntry64 {
    addr: String,
    text: String,
    line: usize,
}

// ---------------------------------------------------------------------------
// RV64 JS boundary: 64-bit values cross as hex strings, never JS Numbers.
// Counters (cycle, stats, log seq) stay numeric; they are bounded by the
// cycle cap and are not machine words.
// ---------------------------------------------------------------------------

/// `0x` + exactly 16 lowercase hex digits.
pub(crate) fn hex64(value: u64) -> String {
    format!("0x{value:016x}")
}

#[derive(serde::Serialize)]
struct JsStage64 {
    name: &'static str,
    state: StageState,
    text: Option<String>,
    pc: Option<String>,
    line: Option<usize>,
    detail: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    latch: Option<JsLatch64>,
}

/// `StageLatch` with the same field names; every 64-bit value (register
/// values, immediates, operands, results, addresses, data) is a hex string.
#[derive(serde::Serialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
enum JsLatch64 {
    Id {
        #[serde(skip_serializing_if = "Option::is_none")]
        rs1: Option<u8>,
        #[serde(skip_serializing_if = "Option::is_none")]
        rs1_value: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        rs2: Option<u8>,
        #[serde(skip_serializing_if = "Option::is_none")]
        rs2_value: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        imm: Option<String>,
    },
    Ex {
        #[serde(skip_serializing_if = "Option::is_none")]
        operand_a: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        operand_b: Option<String>,
        alu_op: Op64,
        #[serde(skip_serializing_if = "Option::is_none")]
        result: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        taken: Option<bool>,
        #[serde(skip_serializing_if = "Option::is_none")]
        target: Option<String>,
    },
    Mem {
        access: MemAccess,
        #[serde(skip_serializing_if = "Option::is_none")]
        address: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        size: Option<u8>,
        #[serde(skip_serializing_if = "Option::is_none")]
        data: Option<String>,
    },
    Wb {
        #[serde(skip_serializing_if = "Option::is_none")]
        rd: Option<u8>,
        #[serde(skip_serializing_if = "Option::is_none")]
        value: Option<String>,
    },
}

impl From<&StageLatch> for JsLatch64 {
    fn from(l: &StageLatch) -> Self {
        let h = |v: Option<u64>| v.map(hex64);
        match *l {
            StageLatch::Id(l) => JsLatch64::Id {
                rs1: l.rs1,
                rs1_value: h(l.rs1_value),
                rs2: l.rs2,
                rs2_value: h(l.rs2_value),
                imm: h(l.imm.map(|i| i as u64)),
            },
            StageLatch::Ex(l) => JsLatch64::Ex {
                operand_a: h(l.operand_a),
                operand_b: h(l.operand_b),
                alu_op: l.alu_op,
                result: h(l.result),
                taken: l.taken,
                target: h(l.target),
            },
            StageLatch::Mem(l) => JsLatch64::Mem {
                access: l.access,
                address: h(l.address),
                size: l.size,
                data: h(l.data),
            },
            StageLatch::Wb(l) => JsLatch64::Wb {
                rd: l.rd,
                value: h(l.value),
            },
        }
    }
}

#[derive(serde::Serialize)]
struct JsForward64 {
    from: &'static str,
    reg: String,
    operand: &'static str,
    value: String,
}

#[derive(serde::Serialize)]
struct JsFlush64 {
    stage: &'static str,
    text: String,
    pc: String,
}

#[derive(serde::Serialize)]
struct JsPredictor64 {
    pc: String,
    text: String,
    stage: &'static str,
    predicted_taken: bool,
    counter: u8,
    actual_taken: Option<bool>,
    mispredicted: Option<bool>,
}

#[derive(serde::Serialize)]
struct JsRegWrite64 {
    reg: u8,
    name: String,
    before: String,
    after: String,
}

#[derive(serde::Serialize)]
struct JsCycleView64 {
    forwards: Vec<JsForward64>,
    flushed: Vec<JsFlush64>,
    stall: Option<String>,
    predictor: Option<JsPredictor64>,
    reg_writes: Vec<JsRegWrite64>,
}

#[derive(serde::Serialize)]
struct JsSnapshot64 {
    xlen: u8,
    cycle: u64,
    pc: String,
    halted: bool,
    halt: Option<HaltInfo>,
    stages: Vec<JsStage64>,
    view: JsCycleView64,
    registers: Vec<String>,
    stats: Stats,
    log: Vec<LogLine>,
    can_step_back: bool,
    #[serde(skip_serializing_if = "String::is_empty")]
    printed: String,
}

impl From<&Snapshot64> for JsSnapshot64 {
    fn from(s: &Snapshot64) -> Self {
        Self {
            xlen: 64,
            cycle: s.cycle,
            pc: hex64(s.pc),
            halted: s.halted,
            halt: s.halt.clone(),
            stages: s
                .stages
                .iter()
                .map(|st| JsStage64 {
                    name: st.name,
                    state: st.state.clone(),
                    text: st.text.clone(),
                    pc: st.pc.map(hex64),
                    line: st.line,
                    detail: st.detail.clone(),
                    latch: st.latch.as_ref().map(JsLatch64::from),
                })
                .collect(),
            view: JsCycleView64 {
                forwards: s
                    .view
                    .forwards
                    .iter()
                    .map(|f| JsForward64 {
                        from: f.from,
                        reg: f.reg.clone(),
                        operand: f.operand,
                        value: hex64(f.value),
                    })
                    .collect(),
                flushed: s
                    .view
                    .flushed
                    .iter()
                    .map(|f| JsFlush64 {
                        stage: f.stage,
                        text: f.text.clone(),
                        pc: hex64(f.pc),
                    })
                    .collect(),
                stall: s.view.stall.clone(),
                predictor: s.view.predictor.as_ref().map(|p| JsPredictor64 {
                    pc: hex64(p.pc),
                    text: p.text.clone(),
                    stage: p.stage,
                    predicted_taken: p.predicted_taken,
                    counter: p.counter,
                    actual_taken: p.actual_taken,
                    mispredicted: p.mispredicted,
                }),
                reg_writes: s
                    .view
                    .reg_writes
                    .iter()
                    .map(|w| JsRegWrite64 {
                        reg: w.reg,
                        name: w.name.clone(),
                        before: hex64(w.before),
                        after: hex64(w.after),
                    })
                    .collect(),
            },
            registers: s.registers.iter().copied().map(hex64).collect(),
            stats: s.stats,
            log: s.log.clone(),
            can_step_back: s.can_step_back,
            printed: s.printed.clone(),
        }
    }
}

#[derive(serde::Serialize)]
struct Rv64AssembleError {
    ok: bool,
    output: Option<String>,
    line: usize,
    message: String,
    errors: Vec<AsmError64>,
}

impl Rv64AssembleError {
    fn from_errors(errors: Vec<AsmError64>) -> Self {
        let (line, message) = errors
            .first()
            .map(|e| (e.line, e.message.clone()))
            .unwrap_or((0, "assembly failed".to_string()));
        Self {
            ok: false,
            output: None,
            line,
            message,
            errors,
        }
    }
}

type Rv64RunResult = sim_engine::report::RunReport;


fn run_rv64_result(source: &str, max_cycles: u64) -> Rv64RunResult {
    // One source of truth with the CLI (`riscvsim run --xlen=64 --json`).
    sim_engine::report::run64(source, max_cycles)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex64_is_always_sixteen_digits() {
        assert_eq!(hex64(0), "0x0000000000000000");
        assert_eq!(hex64(u64::MAX), "0xffffffffffffffff");
        // 2^53 + 1: the first integer a JS Number cannot represent.
        assert_eq!(hex64((1u64 << 53) + 1), "0x0020000000000001");
    }

    #[test]
    fn snapshot_carries_values_above_2_pow_53_exactly() {
        let program = assemble64("li x5, 0x20000000000001\nli x6, 0xfedcba9876543210\necall\n")
            .expect("assembles");
        let mut p = Pipeline64::new(program);
        p.run(10_000);
        let js = JsSnapshot64::from(&p.snapshot());
        assert_eq!(js.registers[5], "0x0020000000000001");
        assert_eq!(js.registers[6], "0xfedcba9876543210");
        assert_eq!(js.registers[0], "0x0000000000000000");
        assert!(js.registers.iter().all(|r| r.len() == 18));
        assert_eq!(js.pc.len(), 18);
    }

    /// Strip every `,"latch":{...}` member (always the last member of a
    /// stage object) from serialized JSON.
    fn strip_latch(json: &str) -> String {
        let mut out = String::new();
        let mut rest = json;
        while let Some(pos) = rest.find(",\"latch\":{") {
            out.push_str(&rest[..pos]);
            let obj = &rest[pos + 9..];
            let mut depth = 0;
            let end = obj
                .char_indices()
                .find_map(|(i, c)| {
                    depth += (c == '{') as i32 - (c == '}') as i32;
                    (depth == 0).then_some(i + 1)
                })
                .unwrap();
            rest = &obj[end..];
        }
        out.push_str(rest);
        out
    }

    /// Serializer parity: with `latch` removed, the RV64 JS snapshot is
    /// byte-identical to what it was before latches existed (a snapshot whose
    /// latches are cleared serializes exactly as the pre-latch struct did,
    /// since `latch` is skipped when None). Covers every RV64 corpus program.
    #[test]
    fn js64_snapshot_minus_latch_is_unchanged() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../sim-engine/tests/pipeline_corpus");
        let mut programs = 0;
        let mut saw_latch = false;
        // Sorted: read_dir order differs between file systems.
        let mut paths: Vec<_> = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().path()).collect();
        paths.sort();
        for path in paths {
            if !path.to_string_lossy().ends_with(".rv64.s") {
                continue;
            }
            let Ok(program) = assemble64(&std::fs::read_to_string(&path).unwrap()) else {
                continue;
            };
            programs += 1;
            let mut p = Pipeline64::new(program);
            while !p.halted() && p.stats().cycles < 3_000 {
                p.step_cycle();
                let snap = p.snapshot();
                let with = serde_json::to_string(&JsSnapshot64::from(&snap)).unwrap();
                let mut cleared = snap.clone();
                cleared.stages.iter_mut().for_each(|s| s.latch = None);
                let without = serde_json::to_string(&JsSnapshot64::from(&cleared)).unwrap();
                saw_latch |= with != without;
                assert_eq!(strip_latch(&with), without, "{}", path.display());
            }
        }
        assert!(programs >= 20 && saw_latch);
    }

    #[test]
    fn js64_latch_values_are_hex_strings_above_2_pow_32() {
        let program = assemble64(
            ".data\nv: .dword 0\n.text\nla x2, v\nli x5, 0x123456789\nnop\nnop\nnop\n\
             add x6, x5, x5\nsd x6, 0(x2)\nld x7, 0(x2)\naddi x8, x0, -2\n",
        )
        .unwrap();
        let mut p = Pipeline64::new(program);
        let mut seen = std::collections::BTreeMap::new();
        while !p.halted() {
            p.step_cycle();
            let js = serde_json::to_value(JsSnapshot64::from(&p.snapshot())).unwrap();
            for st in js["stages"].as_array().unwrap() {
                let text = st["text"].as_str().unwrap_or("").to_string();
                if let Some(l) = st.get("latch") {
                    seen.insert((st["name"].as_str().unwrap().to_string(), text), l.clone());
                }
            }
        }
        let get = |stage: &str, text: &str| seen[&(stage.to_string(), text.to_string())].clone();
        let ex = get("EX", "add x6, x5, x5");
        assert_eq!(ex["kind"], "ex");
        assert_eq!(ex["operand_a"], "0x0000000123456789");
        assert_eq!(ex["operand_b"], "0x0000000123456789");
        assert_eq!(ex["result"], "0x00000002468acf12");
        assert_eq!(ex["alu_op"], "add");
        let id = get("ID", "add x6, x5, x5");
        assert_eq!(id["rs1"], 5);
        assert_eq!(id["rs1_value"], "0x0000000123456789");
        assert!(id.get("imm").is_none());
        let mem = get("MEM", "sd x6, 0(x2)");
        assert_eq!(mem["access"], "store");
        assert_eq!(mem["size"], 8);
        assert_eq!(mem["address"], "0x0000000010000000");
        assert_eq!(mem["data"], "0x00000002468acf12");
        let wb = get("WB", "ld x7, 0(x2)");
        assert_eq!(wb, serde_json::json!({"kind": "wb", "rd": 7, "value": "0x00000002468acf12"}));
        let id = get("ID", "addi x8, x0, -2");
        assert_eq!(id["imm"], "0xfffffffffffffffe");
    }

    #[test]
    fn run_result_reports_assembly_errors_with_line() {
        let r = run_rv64_result("addi x1, x0, 1\nfmul.d f1, f2, f3\n", 1000);
        assert!(!r.ok);
        assert_eq!(r.line, 2);
        assert!(r.message.starts_with("unsupported instruction 'fmul.d'"));
        assert!(r.output.is_none());
    }

    #[test]
    fn run_result_reports_runtime_traps_with_line() {
        let r = run_rv64_result("li x1, 3\nld x2, 0(x1)\n", 1000);
        assert!(!r.ok);
        assert_eq!(r.line, 2);
        assert!(r.message.starts_with("misaligned load"), "{}", r.message);
    }

    #[test]
    fn run_result_success_lists_changed_registers() {
        let r = run_rv64_result("li a0, -1\necall\n", 1000);
        assert!(r.ok, "{}", r.message);
        assert_eq!(r.line, 0);
        assert_eq!(r.registers[10], "0xffffffffffffffff");
        assert_eq!(
            r.output.as_deref(),
            Some("x10 (a0) = 0xffffffffffffffff (-1)")
        );
    }

    #[test]
    fn assemble_error_uses_shared_shape() {
        let e = Rv64AssembleError::from_errors(assemble64("nop\nbogus x1\n").unwrap_err());
        assert!(!e.ok);
        assert_eq!(e.line, 2);
        assert!(e.message.contains("unknown instruction 'bogus'"));
        assert_eq!(e.errors.len(), 1);
    }
}
