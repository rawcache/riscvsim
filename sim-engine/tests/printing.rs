//! Printing with `ecall`, on RV32 and RV64.

use sim_engine::{assemble, assemble64, rv32_to_rv64, rv64_to_rv32, Pipeline, Pipeline64};

macro_rules! both {
    ($src:expr => |$p:ident| $body:block) => {{
        let source = $src;
        {
            let mut $p = Pipeline::new(assemble(source).unwrap());
            $body
        }
        {
            let mut $p = Pipeline64::new(assemble64(source).unwrap());
            $body
        }
    }};
}

/// Runs at both widths and expects the same text, no error, and `a0`.
fn prints(source: &str, text: &str, a0: i64) {
    both!(source => |p| {
        assert!(p.run(200_000), "still running");
        let halt = p.snapshot().halt.unwrap();
        assert_eq!(serde_json::to_value(&halt.kind).unwrap(), "complete", "{}", halt.message);
        assert_eq!(String::from_utf8_lossy(p.printed()), text);
        assert_eq!(p.snapshot().printed, text);
        assert_eq!(p.registers()[10] as i32 as i64, a0);
    });
}

fn stops(source: &str, says: &str) {
    both!(source => |p| {
        assert!(p.run(2_000_000), "still running");
        let halt = p.snapshot().halt.unwrap();
        assert!(halt.message.contains(says), "{}", halt.message);
    });
}

#[test]
fn every_print_number_prints() {
    prints("li a0, 15\nli a7, 1\necall\nli a7, 10\necall\n", "15", 15);
    prints("li a0, -7\nli a7, 1\necall\nli a7, 10\necall\n", "-7", -7);
    prints("li a0, 0\nli a7, 1\necall\nli a7, 0\necall\n", "0", 0);
    prints("li a0, -2147483648\nli a7, 1\necall\nli a7, 10\necall\n", "-2147483648", i32::MIN.into());
    prints("li a0, 65\nli a7, 11\necall\nli a7, 10\necall\n", "A", 65);
    prints("li a0, 255\nli a7, 34\necall\nli a7, 36\necall\nli a7, 10\necall\n", "ff255", 255);
    prints(".data\nt: .string \"Hello!\\n\"\ne: .string \"\"\n.text\nla a0, t\nli a7, 4\necall\nla a0, e\necall\nli a0, 3\nli a7, 10\necall\n", "Hello!\n", 3);
}

#[test]
fn unsigned_and_hex_use_the_whole_register() {
    let source = "li a0, -1\nli a7, 36\necall\nli a7, 34\necall\nli a7, 10\necall\n";
    let mut p = Pipeline::new(assemble(source).unwrap());
    p.run(1000);
    assert_eq!(p.snapshot().printed, "4294967295ffffffff");
    let mut p = Pipeline64::new(assemble64(source).unwrap());
    p.run(1000);
    assert_eq!(p.snapshot().printed, "18446744073709551615ffffffffffffffff");
    // The converted program still prints what the RV32 one did.
    let mut p = Pipeline64::new(assemble64(&rv32_to_rv64(source).unwrap()).unwrap());
    p.run(1000);
    assert_eq!(p.snapshot().printed, "4294967295ffffffff");
    assert_eq!(p.registers()[10], u64::MAX);
    assert!(rv64_to_rv32(source).unwrap_err().message.contains("64 bits of a0"));
}

#[test]
fn any_other_number_ends_the_program() {
    for number in ["", "li a7, 0\n", "li a7, 10\n", "li a7, 93\n", "li a7, 5\n"] {
        prints(&format!("{number}li a0, 9\necall\nli a0, 1\nli a7, 1\necall\n"), "", 9);
    }
}

#[test]
fn registers_set_just_ahead_are_seen() {
    // From an ALU instruction, a load, and a load of a7 itself.
    prints("li a7, 1\nli a0, 4\naddi a0, a0, 1\necall\nli a7, 10\necall\n", "5", 5);
    prints(".data\nn: .word 42, 1\n.text\nla t0, n\nlw a7, 4(t0)\nlw a0, 0(t0)\necall\nli a7, 10\necall\n", "42", 42);
    prints(".data\nn: .word 42, 1\n.text\nla t0, n\nlw a0, 0(t0)\nlw a7, 4(t0)\necall\nmv a7, zero\necall\n", "42", 42);
}

#[test]
fn nothing_after_an_ecall_happens_before_it_is_done() {
    both!(".data\nn: .word 1\n.text\nla t0, n\nli a0, 7\nli a7, 1\necall\nli a0, 8\nsw a0, 0(t0)\nli a7, 10\necall\n" => |p| {
        while p.printed().is_empty() {
            assert!(!p.halted());
            assert_eq!(p.read_memory(sim_engine::DATA_BASE.into(), 1), [1]);
            assert!(p.registers()[10] == 0 || p.registers()[10] == 7);
            p.step_cycle();
        }
        assert_eq!(p.registers()[10], 7);
        assert!(p.run(100));
        assert_eq!(p.registers()[10], 8);
        assert_eq!(p.read_memory(sim_engine::DATA_BASE.into(), 1), [8]);
    });
    // The same with an ending ecall: the store after it never happens.
    both!(".data\nn: .word 1\n.text\nla t0, n\nli a0, 7\necall\nsw a0, 0(t0)\n" => |p| {
        assert!(p.run(100));
        assert_eq!(p.read_memory(sim_engine::DATA_BASE.into(), 1), [1]);
    });
}

#[test]
fn a_loop_prints_and_stepping_back_takes_it_away() {
    let source = "li s0, 3\nli a7, 1\nagain: mv a0, s0\necall\naddi s0, s0, -1\nbnez s0, again\nli a7, 10\necall\n";
    prints(source, "321", 1);
    both!(source => |p| {
        let mut seen = vec![p.printed().to_vec()];
        while !p.halted() {
            p.step_cycle();
            seen.push(p.printed().to_vec());
        }
        assert_eq!(p.printed(), b"321");
        while let Some(expected) = seen.pop() {
            assert_eq!(p.printed(), expected);
            assert_eq!(p.step_back(), !seen.is_empty());
        }
        assert!(p.printed().is_empty() && p.snapshot().printed.is_empty());
        assert!(p.run(1000));
        assert_eq!(p.printed(), b"321");
        p.reset();
        assert!(p.printed().is_empty());
    });
}

#[test]
fn a_wrongly_guessed_path_prints_nothing() {
    // The branch is taken, and the ecall right after it is thrown away.
    prints("li a7, 1\nli a0, 5\nbeq a0, a0, on\necall\non: li a7, 10\necall\n", "", 5);
}

#[test]
fn printing_has_limits() {
    stops("li a7, 11\nli a0, 65\nagain: ecall\nj again\n", "more than 64 KB");
    let long = format!(".data\nt: .string \"{}\"\n.text\nla a0, t\nli a7, 4\necall\n", "x".repeat(5000));
    stops(&long, "no zero byte");
    let fits = format!(".data\nt: .string \"{}\"\n.text\nla a0, t\nli a7, 4\necall\nli a0, 0\nli a7, 10\necall\n", "x".repeat(4095));
    prints(&fits, &"x".repeat(4095), 0);
}
