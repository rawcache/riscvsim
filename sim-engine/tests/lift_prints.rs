//! Hand-written RISC-V that prints, turned back into C.

use sim_engine::{assemble, c_to_asm, lift_to_c, LiftOptions, Pipeline};

fn end(asm: &str) -> (u32, Vec<u8>) {
    let mut p = Pipeline::new(assemble(asm).unwrap());
    assert!(p.run(100_000), "does not end");
    (p.registers()[10], p.printed().to_vec())
}

/// The C, after checking that it prints the same and ends with the same a0,
/// for both kinds of output registers.
fn lifts(asm: &str) -> String {
    let mut texts = Vec::new();
    for options in [LiftOptions::default(), LiftOptions::simulator()] {
        let lifted = lift_to_c(asm, &options).unwrap();
        assert!(lifted.complete, "{:?}\n{}", lifted.warnings, lifted.c);
        let back = c_to_asm(&lifted.c).unwrap_or_else(|e| panic!("line {}: {}\n{}", e.line, e.message, lifted.c));
        assert_eq!(end(&back), end(asm), "{}", lifted.c);
        texts.push(lifted.c);
    }
    texts.pop().unwrap()
}

const HI: &str = ".data\nmsg: .string \"Hi\\n\"\n.text\n";

#[test]
fn text_and_a_number_become_two_printf_lines() {
    let c = lifts(&format!("{HI}la a0, msg\nli a7, 4\necall\nli a0, 42\nli a7, 1\necall\nli a7, 10\necall\n"));
    assert_eq!(c, "#include <stdio.h>\n\nint main() {\n    printf(\"Hi\\n\");\n    printf(\"%d\", 42);\n    return 42;\n}\n");
    // The same with a7 first, with a main label, and without an ending ecall.
    for program in [
        "li a7, 4\nla a0, msg\necall\nli a7, 1\nli a0, 42\necall\nli a7, 10\necall\n",
        ".globl main\nmain:\nla a0, msg\nli a7, 4\necall\nli a0, 42\nli a7, 1\necall\nli a7, 10\necall\n",
        "la a0, msg\nli a7, 4\necall\nli a0, 42\nli a7, 1\necall\n",
    ] {
        assert_eq!(lifts(&format!("{HI}{program}")), c);
    }
}

#[test]
fn text_is_found_through_another_register_and_in_a_loop() {
    let c = lifts(&format!("{HI}la t0, msg\nmv a0, t0\nli a7, 4\necall\nli a0, 0\nli a7, 10\necall\n"));
    assert!(c.contains("printf(\"Hi\\n\");"), "{c}");
    let c = lifts(&format!("{HI}li t0, 0\nloop:\nmv a0, t0\nli a7, 1\necall\nla a0, msg\nli a7, 4\necall\naddi t0, t0, 1\nli t1, 3\nblt t0, t1, loop\nli a0, 0\nli a7, 10\necall\n"));
    assert!(c.contains("printf(\"%d\", t0);") && c.contains("printf(\"Hi\\n\");"), "{c}");
    // Registers the program leaves set are still named.
    assert!(c.contains("/* registers left set: t0, t1 */"), "{c}");
}

#[test]
fn text_from_an_address_that_is_not_certain_is_refused() {
    let asm = format!("{HI}li t1, 1\nla t0, msg\nbeqz t1, on\naddi t0, t0, 1\non:\nmv a0, t0\nli a7, 4\necall\nli a7, 10\necall\n");
    let lifted = lift_to_c(&asm, &LiftOptions::simulator()).unwrap();
    assert!(!lifted.complete && lifted.warnings[0].message.contains("not certain"), "{}", lifted.c);
}
