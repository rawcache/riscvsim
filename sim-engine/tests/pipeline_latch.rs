//! Per-stage latch contents exposed on pipeline snapshots (`StageView::latch`)
//! for both the RV32 and RV64 pipelines.

use sim_engine::{assemble, assemble64, Pipeline, Pipeline64};

macro_rules! latch_helpers {
    ($m:ident, $pipe:ty, $asm:path) => {
        mod $m {
            pub use sim_engine::$m::*;
            pub type P = $pipe;

            pub fn pipe(src: &str) -> P {
                <$pipe>::new($asm(src).expect("assembles"))
            }

            /// Step until `stage` holds a real instruction whose text starts
            /// with `text`; return that cycle's snapshot.
            pub fn at(p: &mut P, stage: &str, text: &str) -> Snapshot {
                for _ in 0..200 {
                    p.step_cycle();
                    let s = p.snapshot();
                    let st = &s.stages[idx(stage)];
                    if st.state == StageState::Normal
                        && st.text.as_deref().is_some_and(|t| t.starts_with(text))
                    {
                        return s;
                    }
                    assert!(!p.halted(), "halted before '{text}' reached {stage}");
                }
                panic!("'{text}' never reached {stage}");
            }

            pub fn idx(stage: &str) -> usize {
                ["IF", "ID", "EX", "MEM", "WB"].iter().position(|s| *s == stage).unwrap()
            }

            pub fn latch(s: &Snapshot, stage: &str) -> Option<StageLatch> {
                s.stages[idx(stage)].latch
            }

            pub fn id(s: &Snapshot) -> IdLatch {
                match latch(s, "ID") {
                    Some(StageLatch::Id(l)) => l,
                    other => panic!("ID latch: {other:?}"),
                }
            }
            pub fn ex(s: &Snapshot) -> ExLatch {
                match latch(s, "EX") {
                    Some(StageLatch::Ex(l)) => l,
                    other => panic!("EX latch: {other:?}"),
                }
            }
            pub fn mem(s: &Snapshot) -> MemLatch {
                match latch(s, "MEM") {
                    Some(StageLatch::Mem(l)) => l,
                    other => panic!("MEM latch: {other:?}"),
                }
            }
            pub fn wb(s: &Snapshot) -> WbLatch {
                match latch(s, "WB") {
                    Some(StageLatch::Wb(l)) => l,
                    other => panic!("WB latch: {other:?}"),
                }
            }

            /// Every bubble/flushed/empty stage and IF carries no latch;
            /// a stalled ID (held in IF/ID) latches nothing either.
            pub fn assert_no_latch_on_bubbles(s: &Snapshot) {
                for st in &s.stages {
                    if st.state != StageState::Normal || st.name == "IF" {
                        assert!(st.latch.is_none(), "{} {:?} has latch {:?}", st.name, st.state, st.latch);
                    }
                }
                if s.view.stall.is_some() {
                    assert!(s.stages[1].latch.is_none(), "stalled ID must not latch");
                }
            }
        }
    };
}

latch_helpers!(pipeline, Pipeline, sim_engine::assemble);
latch_helpers!(pipeline64, Pipeline64, sim_engine::assemble64);

const NOPS: &str = "nop\nnop\nnop\n";

macro_rules! common_tests {
    ($m:ident, $w:ty, $i:ty, $alu:ident, $op:path) => {
        mod $alu {
            use super::$m::*;
            use super::NOPS;
            use sim_engine::DATA_BASE;
            use $op as Op;

            #[test]
            fn addi_id_registers_and_immediate_ex_operands_and_result() {
                let src = format!("addi x3, x0, 10\n{NOPS}addi x4, x3, -2\n");
                let mut p = pipe(&src);
                let s = at(&mut p, "ID", "addi x4");
                let l = id(&s);
                assert_eq!(l.rs1, Some(3));
                assert_eq!(l.rs1_value, Some(10 as $w));
                assert_eq!((l.rs2, l.rs2_value), (None, None));
                assert_eq!(l.imm, Some(-2 as $i));
                let s = at(&mut p, "EX", "addi x4");
                let l = ex(&s);
                assert_eq!(l.operand_a, Some(10 as $w));
                assert_eq!(l.operand_b, None);
                assert_eq!(l.alu_op, Op::Addi);
                assert_eq!(l.result, Some(8 as $w));
                assert_eq!((l.taken, l.target), (None, None));
                let s = at(&mut p, "WB", "addi x4");
                assert_eq!(wb(&s), WbLatch { rd: Some(4), value: Some(8 as $w) });
            }

            #[test]
            fn r_type_has_no_immediate_and_both_operands() {
                let src = format!("addi x1, x0, 6\naddi x2, x0, 7\n{NOPS}mul x3, x1, x2\n");
                let mut p = pipe(&src);
                let l = id(&at(&mut p, "ID", "mul"));
                assert_eq!((l.rs1, l.rs1_value, l.rs2, l.rs2_value, l.imm),
                    (Some(1), Some(6 as $w), Some(2), Some(7 as $w), None));
                let l = ex(&at(&mut p, "EX", "mul"));
                assert_eq!((l.operand_a, l.operand_b, l.result), (Some(6 as $w), Some(7 as $w), Some(42 as $w)));
                assert_eq!(l.alu_op, Op::Mul);
            }

            #[test]
            fn forwarded_operand_shows_forwarded_value() {
                let mut p = pipe("addi x1, x0, 5\naddi x2, x1, 3\n");
                // ID read the stale register file value...
                let s = at(&mut p, "ID", "addi x2");
                assert_eq!(id(&s).rs1_value, Some(0 as $w));
                // ...EX sees the EX/MEM-forwarded one.
                let s = at(&mut p, "EX", "addi x2");
                assert!(s.view.forwards.iter().any(|f| f.from == "exmem" && f.operand == "rs1"));
                assert_eq!(ex(&s).operand_a, Some(5 as $w));
                assert_eq!(ex(&s).result, Some(8 as $w));
            }

            #[test]
            fn store_and_load_mem_address_size_and_data() {
                let src = format!(
                    ".data\nv: .word 0x11223344\npad: .word 0\n.text\nla x2, v\nli x3, 0x1A5\n{NOPS}\
                     lw x1, 0(x2)\nsw x3, 4(x2)\nsb x3, 5(x2)\nlbu x5, 5(x2)\n"
                );
                let base = DATA_BASE as $w;
                let mut p = pipe(&src);
                let m = mem(&at(&mut p, "MEM", "lw"));
                assert_eq!(m, MemLatch { access: MemAccess::Load, address: Some(base), size: Some(4), data: Some(0x11223344) });
                let m = mem(&at(&mut p, "MEM", "sw"));
                assert_eq!(m, MemLatch { access: MemAccess::Store, address: Some(base + 4), size: Some(4), data: Some(0x1A5) });
                let m = mem(&at(&mut p, "MEM", "sb"));
                // Store data is what was written: truncated to the access size.
                assert_eq!(m, MemLatch { access: MemAccess::Store, address: Some(base + 5), size: Some(1), data: Some(0xA5) });
                let m = mem(&at(&mut p, "MEM", "lbu"));
                assert_eq!(m, MemLatch { access: MemAccess::Load, address: Some(base + 5), size: Some(1), data: Some(0xA5) });
                let s = at(&mut p, "WB", "lbu");
                assert_eq!(wb(&s), WbLatch { rd: Some(5), value: Some(0xA5) });
            }

            #[test]
            fn non_memory_instruction_has_access_none() {
                let mut p = pipe("addi x1, x0, 1\n");
                let m = mem(&at(&mut p, "MEM", "addi"));
                assert_eq!(m, MemLatch { access: MemAccess::None, address: None, size: None, data: None });
            }

            #[test]
            fn taken_and_not_taken_branches() {
                let src = format!(
                    "addi x1, x0, 1\n{NOPS}bne x1, x1, skip\nbeq x1, x1, skip\naddi x5, x0, 9\nskip:\naddi x6, x0, 1\n"
                );
                let mut p = pipe(&src);
                let skip = 4 * 7; // addi + 3 nops + bne + beq + addi
                let s = at(&mut p, "EX", "bne");
                let l = ex(&s);
                assert_eq!(l.taken, Some(false));
                assert_eq!(l.target, Some(skip as $w));
                assert_eq!(l.result, None);
                assert_eq!((l.operand_a, l.operand_b), (Some(1 as $w), Some(1 as $w)));
                assert_eq!(l.alu_op, Op::Bne);
                let s = at(&mut p, "EX", "beq");
                assert_eq!((ex(&s).taken, ex(&s).target), (Some(true), Some(skip as $w)));
                // Cold BTB => mispredicted => IF/ID flushed this cycle.
                assert!(!s.view.flushed.is_empty());
                assert_no_latch_on_bubbles(&s);
                // The flush bubbles then travel down; no stage on them latches.
                let mut flushed_stages = 0;
                let s = loop {
                    p.step_cycle();
                    let s = p.snapshot();
                    assert_no_latch_on_bubbles(&s);
                    flushed_stages += s.stages.iter().filter(|st| st.state == StageState::Flush).count();
                    if s.stages[4].text.as_deref().is_some_and(|t| t.starts_with("beq")) {
                        break s;
                    }
                };
                assert!(flushed_stages >= 2, "flush bubbles reached EX/MEM");
                assert_eq!(wb(&s), WbLatch { rd: None, value: None });
            }

            #[test]
            fn jal_reports_link_result_taken_and_target() {
                let mut p = pipe("jal x1, f\nnop\nf:\naddi x2, x0, 1\n");
                let l = ex(&at(&mut p, "EX", "jal"));
                assert_eq!((l.taken, l.target, l.result), (Some(true), Some(8 as $w), Some(4 as $w)));
                assert_eq!(l.operand_a, None);
            }

            #[test]
            fn load_use_stall_bubble_has_no_latch() {
                let src = ".data\nv: .word 41\n.text\nla x2, v\nnop\nnop\nnop\nlw x1, 0(x2)\nadd x3, x1, x1\n";
                let mut p = pipe(src);
                let mut saw_stall = false;
                let mut saw_bubble = false;
                while !p.halted() {
                    p.step_cycle();
                    let s = p.snapshot();
                    assert_no_latch_on_bubbles(&s);
                    saw_stall |= s.view.stall.is_some();
                    saw_bubble |= s.stages.iter().any(|st| st.state == StageState::Stall);
                }
                assert!(saw_stall && saw_bubble);
                // After the stall, EX sees the load value via MEM/WB.
                let mut p = pipe(src);
                let s = at(&mut p, "EX", "add x3");
                assert_eq!(ex(&s).operand_a, Some(41 as $w));
                assert_eq!(ex(&s).result, Some(82 as $w));
            }

            #[test]
            fn x0_destination_reports_none() {
                let mut p = pipe("addi x0, x0, 5\n");
                let s = at(&mut p, "EX", "addi");
                // EX latches what the ALU computed...
                assert_eq!(ex(&s).result, Some(5 as $w));
                // ...but WB writes nothing, matching `reg_writes` (no entry).
                let s = at(&mut p, "WB", "addi");
                assert!(s.view.reg_writes.is_empty());
                assert_eq!(wb(&s), WbLatch { rd: None, value: None });
            }

            #[test]
            fn json_shape_empty_stages_and_if_add_nothing() {
                let mut p = pipe("addi x0, x0, 5\naddi x1, x0, 1\n");
                p.step_cycle();
                let json = serde_json::to_value(p.snapshot()).unwrap();
                for st in json["stages"].as_array().unwrap() {
                    assert!(st.get("latch").is_none(), "{st}");
                }
                let s = at(&mut p, "WB", "addi x0");
                let json = serde_json::to_value(&s).unwrap();
                assert_eq!(json["stages"][4]["latch"], serde_json::json!({ "kind": "wb" }));
                let ex = &json["stages"][3]["latch"];
                assert_eq!(ex["kind"], "mem");
                assert_eq!(ex["access"], "none");
                assert!(ex.get("address").is_none());
                let id = &json["stages"][1];
                assert!(id.get("latch").is_none() || id["latch"]["kind"] == "id");
                let mut p = pipe("addi x0, x0, 5\naddi x1, x0, 1\n");
                let s = at(&mut p, "EX", "addi x1");
                let json = serde_json::to_value(&s).unwrap();
                assert_eq!(json["stages"][2]["latch"]["alu_op"], "addi");
                assert!(json["stages"][0].get("latch").is_none());
            }

            #[test]
            fn step_back_restores_latches() {
                let mut p = pipe("addi x1, x0, 5\naddi x2, x1, 3\nadd x3, x2, x1\n");
                for _ in 0..4 {
                    p.step_cycle();
                }
                let before = serde_json::to_string(&p.snapshot()).unwrap();
                p.step_cycle();
                assert!(p.step_back());
                assert_eq!(serde_json::to_string(&p.snapshot()).unwrap(), before);
            }
        }
    };
}

common_tests!(pipeline, u32, i32, rv32, sim_engine::assembler::Op);
common_tests!(pipeline64, u64, i64, rv64, sim_engine::Op64);

#[test]
fn rv64_values_above_2_pow_32() {
    use pipeline64::*;
    let src = format!(
        ".data\nv: .dword 0\n.text\nla x2, v\nli x5, 0x123456789\n{NOPS}add x6, x5, x5\nsd x6, 0(x2)\nld x7, 0(x2)\n"
    );
    let big: u64 = 0x1_2345_6789;
    let mut p = pipe(&src);
    let s = at(&mut p, "ID", "add x6");
    assert_eq!((id(&s).rs1_value, id(&s).rs2_value), (Some(big), Some(big)));
    let l = ex(&at(&mut p, "EX", "add x6"));
    assert_eq!((l.operand_a, l.operand_b, l.result), (Some(big), Some(big), Some(2 * big)));
    // sd's rs2 is forwarded from add (EX/MEM).
    let s = at(&mut p, "EX", "sd");
    assert_eq!(ex(&s).operand_b, Some(2 * big));
    let m = mem(&at(&mut p, "MEM", "sd"));
    assert_eq!((m.access, m.size, m.data), (MemAccess::Store, Some(8), Some(2 * big)));
    let m = mem(&at(&mut p, "MEM", "ld"));
    assert_eq!((m.access, m.size, m.data), (MemAccess::Load, Some(8), Some(2 * big)));
    let s = at(&mut p, "WB", "ld");
    assert_eq!(wb(&s), WbLatch { rd: Some(7), value: Some(2 * big) });
    // Engine-side serde keeps u64 as a JSON integer (exact, like `registers`).
    let json = serde_json::to_value(&s).unwrap();
    assert_eq!(json["stages"][4]["latch"]["value"].as_u64(), Some(2 * big));
}

#[test]
fn both_xlens_expose_identical_latch_field_names() {
    fn keys(v: &serde_json::Value, out: &mut std::collections::BTreeSet<String>) {
        for st in v["stages"].as_array().unwrap() {
            if let Some(l) = st.get("latch").and_then(|l| l.as_object()) {
                for k in l.keys() {
                    out.insert(format!("{}.{k}", l["kind"].as_str().unwrap()));
                }
            }
        }
    }
    let src = ".data\nv: .word 3\n.text\nla x2, v\nlw x1, 0(x2)\nsw x1, 4(x2)\nadd x3, x1, x1\nbeq x3, x3, e\nnop\ne:\njal x1, f\nf:\naddi x0, x0, 1\n";
    let (mut a, mut b) = (Default::default(), Default::default());
    let mut p = Pipeline::new(assemble(src).unwrap());
    let mut q = Pipeline64::new(assemble64(src).unwrap());
    while !p.halted() {
        p.step_cycle();
        keys(&serde_json::to_value(p.snapshot()).unwrap(), &mut a);
    }
    while !q.halted() {
        q.step_cycle();
        keys(&serde_json::to_value(q.snapshot()).unwrap(), &mut b);
    }
    assert_eq!(a, b);
    assert!(a.len() >= 15, "{a:?}");
}
