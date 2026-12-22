//! The same retirement, fault priority and rewind rules apply to both XLENs.
use sim_engine::{assemble, assemble64, Pipeline, Pipeline64};

macro_rules! checks {
    ($suite:ident, $asm:ident, $cpu:ident) => {
        mod $suite {
            use super::*;

            fn cpu(src: &str) -> $cpu {
                $cpu::new($asm(src).unwrap())
            }

            #[test]
            fn misaligned_jump_preserves_older_work_only() {
                for (before, expected) in [
                    ("li a0, 27", 27),
                    ("li t0, 7\nsw t0, 0(sp)\nlw a0, 0(sp)", 7),
                ] {
                    let mut p = cpu(&format!("{before}\njalr a1, 2(zero)\nli a2, 91"));
                    assert!(p.run(100));
                    let snap = p.snapshot();
                    assert!(snap.halt.as_ref().unwrap().message.contains("misaligned"));
                    assert_eq!(&p.registers()[10..13], &[expected, 0, 0]);
                    assert_eq!(p.stats().instructions, before.lines().count() as u64);
                    assert!(p.step_back());
                    assert!(!p.halted());
                    p.step_cycle();
                    assert_eq!(
                        serde_json::to_value(p.snapshot()).unwrap(),
                        serde_json::to_value(snap).unwrap()
                    );
                }
            }

            #[test]
            fn older_memory_error_wins_over_younger_jump() {
                let mut p = cpu("lw t0, 0(zero)\njalr a1, 2(zero)");
                assert!(p.run(100));
                let halt = p.snapshot().halt.unwrap();
                assert!(
                    halt.message.contains("line 1: memory access out of bounds"),
                    "{halt:?}"
                );
                assert_eq!(p.stats().instructions, 0);
                assert_eq!(p.stats().branches, 0);
            }

            #[test]
            fn back_after_limit_restores_the_previous_cycle() {
                let mut p = cpu("loop: addi t0, t0, 1\nj loop");
                for _ in 0..16 {
                    p.step_cycle();
                }
                let before = serde_json::to_value(p.snapshot()).unwrap();
                let seq = p.log_seq();
                assert!(!p.run(17));
                assert!(p.step_back());
                assert_eq!(p.log_seq(), seq);
                assert_eq!(serde_json::to_value(p.snapshot()).unwrap(), before);
            }

            #[test]
            fn back_recovers_evicted_log_entries() {
                let mut p = cpu("loop: addi t0, t0, 1\nj loop");
                for _ in 0..1100 {
                    p.step_cycle();
                }
                let before = p.log_since(0);
                assert_eq!(before.len(), 1000);
                for _ in 0..30 {
                    p.step_cycle();
                }
                for _ in 0..30 {
                    assert!(p.step_back());
                }
                let after = p.log_since(0);
                assert_eq!(after.len(), before.len());
                assert_eq!(
                    serde_json::to_value(after).unwrap(),
                    serde_json::to_value(before).unwrap()
                );
            }
        }
    };
}

checks!(rv32, assemble, Pipeline);
checks!(rv64, assemble64, Pipeline64);
