//! Each instruction of a Rust program knows the line it came from.

use sim_engine::{rust_to_asm, rust_to_asm64, translate_annotated};
use std::collections::BTreeMap;

const PROGRAM: &str = "fn square(x: i32) -> i32 {
    x * x
}

fn answer() -> i32 {
    let values: [i32; 3] = [4, 5, 6];
    let mut total = 0;
    for i in 0..=2 {
        if i == 1 {
            continue;
        }
        total = total.wrapping_add(square(values[i as usize]));
    }
    while total > 50 {
        total -= 1;
    }
    println!(\"{}\", total);
    return total;
}

fn main() {
    std::process::exit(answer());
}
";

#[test]
fn rust_lines_reach_the_assembly() {
    for (xlen, plain) in [(32, rust_to_asm(PROGRAM).unwrap()), (64, rust_to_asm64(PROGRAM).unwrap())] {
        let rows = translate_annotated("rust", xlen, PROGRAM).unwrap();
        // The text is what the plain translation gives.
        let text: Vec<&str> = rows.iter().map(|r| r.text.as_str()).collect();
        assert_eq!(text, plain.lines().collect::<Vec<_>>());
        let mut by_line: BTreeMap<usize, Vec<&str>> = BTreeMap::new();
        for row in &rows {
            if let Some(line) = row.source_line {
                by_line.entry(line).or_default().push(row.text.trim());
            }
        }
        // Every line that does something, and none that does not.
        for line in [2, 6, 7, 8, 9, 10, 12, 14, 15, 17, 18, 22] {
            assert!(by_line.contains_key(&line), "RV{xlen}: nothing for line {line}: {by_line:?}");
        }
        for line in [3, 4, 11, 13, 16, 19, 20, 23] {
            assert!(!by_line.contains_key(&line), "RV{xlen}: line {line} has {:?}", by_line[&line]);
        }
        let has = |line: usize, what: &str| by_line[&line].iter().any(|t| t.contains(what));
        assert!(has(2, "mul"), "{:?}", by_line[&2]);
        assert!(has(12, "square"), "{:?}", by_line[&12]);
        assert!(has(17, "ecall"), "{:?}", by_line[&17]);
        assert!(has(22, "answer"), "{:?}", by_line[&22]);
    }
}

#[test]
fn a_rust_error_keeps_its_line_with_a_line_map() {
    let e = translate_annotated("rust", 32, "fn main() -> i32 {\n    let x: i32 = true;\n    x\n}\n").unwrap_err();
    assert_eq!(e.line, 2, "{}", e.message);
    assert!(translate_annotated("ruby", 32, "").unwrap_err().message.contains("c, cpp and rust"));
}
