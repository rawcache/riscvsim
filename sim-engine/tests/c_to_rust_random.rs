//! Random C programs through the C to Rust translator: compiled again, the
//! Rust gives the same answer. The programs are full of numbers at the edges
//! of their types, where Rust and C part.
//!
//! `TRANSLATE_DUMP=<folder>` also writes each Rust program and its answer
//! down, for a check with a real compiler.

use sim_engine::{assemble, c_to_asm, c_to_rust, cpp_to_asm, rust_to_asm, rust_to_c, rust_to_cpp, Pipeline};

struct Random(u64);

impl Random {
    fn next(&mut self, below: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as usize % below
    }
    fn pick<'a>(&mut self, from: &[&'a str]) -> &'a str {
        from[self.next(from.len())]
    }
}

const NUMBERS: [&str; 16] =
    ["0", "1", "2", "3", "7", "31", "100", "255", "256", "65535", "2147483647", "(-1)", "(-128)", "(-2147483647)", "4000000000u", "5u"];

struct Program<'r> {
    random: &'r mut Random,
    /// Everything that can be read, and what can be assigned.
    readable: Vec<String>,
    writable: Vec<String>,
    names: usize,
    text: String,
}

impl Program<'_> {
    fn value(&mut self, depth: usize) -> String {
        let r = &mut *self.random;
        if depth == 0 || r.next(4) == 0 {
            return match r.next(3) {
                0 => r.pick(&NUMBERS).to_string(),
                _ => self.readable[self.random.next(self.readable.len())].clone(),
            };
        }
        match r.next(13) {
            0 => format!("(-{})", self.value(depth - 1)),
            1 => format!("(~{})", self.value(depth - 1)),
            2 => format!("(!{})", self.value(depth - 1)),
            3 => {
                let t = r.pick(&["int", "unsigned int", "unsigned char", "signed char", "short", "unsigned short"]);
                format!("(({t}){})", self.value(depth - 1))
            }
            4 => {
                let op = r.pick(&["/", "%"]);
                // Never 0: Rust stops there.
                format!("({} {op} (({} & 7) + 1))", self.value(depth - 1), self.value(depth - 1))
            }
            5 => {
                let op = r.pick(&["<<", ">>"]);
                format!("({} {op} ({} & 31))", self.value(depth - 1), self.value(depth - 1))
            }
            6 => {
                let op = r.pick(&["<", "<=", ">", ">=", "==", "!="]);
                format!("({} {op} {})", self.value(depth - 1), self.value(depth - 1))
            }
            7 => {
                let op = r.pick(&["&&", "||"]);
                format!("({} {op} {})", self.value(depth - 1), self.value(depth - 1))
            }
            8 => format!("a[{} & 3]", self.value(depth - 1)),
            9 => format!("mix({}, {})", self.value(depth - 1), self.value(depth - 1)),
            _ => {
                let op = r.pick(&["+", "-", "*", "&", "|", "^"]);
                format!("({} {op} {})", self.value(depth - 1), self.value(depth - 1))
            }
        }
    }

    fn block(&mut self, depth: usize, in_loop: bool, indent: usize) {
        let (readable, writable) = (self.readable.len(), self.writable.len());
        for _ in 0..1 + self.random.next(4) {
            self.statement(depth, in_loop, indent);
        }
        self.readable.truncate(readable);
        self.writable.truncate(writable);
    }

    fn line(&mut self, indent: usize, text: &str) {
        self.text += &format!("{}{text}\n", "    ".repeat(indent));
    }

    fn statement(&mut self, depth: usize, in_loop: bool, indent: usize) {
        let kind = if depth == 0 { self.random.next(5) } else { self.random.next(12) };
        let target = self.writable[self.random.next(self.writable.len())].clone();
        match kind {
            0 => {
                self.names += 1;
                let name = format!("v{}", self.names);
                let t = self.random.pick(&["int", "unsigned int", "unsigned char", "signed char", "short", "int"]);
                let value = self.value(2);
                self.line(indent, &format!("{t} {name} = {value};"));
                self.readable.push(name.clone());
                self.writable.push(name);
            }
            1 => {
                let op = self.random.pick(&["=", "+=", "-=", "*=", "&=", "|=", "^="]);
                let value = self.value(2);
                self.line(indent, &format!("{target} {op} {value};"));
            }
            2 => {
                let step = self.random.pick(&["++", "--"]);
                self.line(indent, &format!("{target}{step};"));
            }
            3 => {
                let (op, value) = (self.random.pick(&["/=", "%=", "<<=", ">>="]), self.value(1));
                self.line(indent, &format!("{target} {op} (({value} & 7) + 1);"));
            }
            4 => {
                let (index, value) = (self.value(1), self.value(2));
                let op = self.random.pick(&["=", "+=", "*="]);
                self.line(indent, &format!("a[{index} & 3] {op} {value};"));
            }
            5 | 6 => {
                let condition = self.value(2);
                self.line(indent, &format!("if ({condition}) {{"));
                self.block(depth - 1, in_loop, indent + 1);
                if self.random.next(2) == 0 {
                    self.line(indent, "} else {");
                    self.block(depth - 1, in_loop, indent + 1);
                }
                self.line(indent, "}");
            }
            7 | 8 => {
                let from = self.random.pick(&["0", "1", "(-2)", "2147483640"]);
                let compare = self.random.pick(&["<", "<="]);
                let end = if from == "2147483640" { "2147483645".to_string() } else { self.random.pick(&["3", "4", "(x & 3)", "(y & 3)"]).to_string() };
                let step = self.random.pick(&["i++", "++i", "i += 1", "i += 2"]);
                self.names += 1;
                let name = format!("i{}", self.names);
                let step = step.replace('i', &name);
                self.line(indent, &format!("for (int {name} = {from}; {name} {compare} {end}; {step}) {{"));
                self.loop_body(&name, depth, indent);
                self.line(indent, "}");
            }
            9 => {
                self.names += 1;
                let name = format!("n{}", self.names);
                self.line(indent, &format!("int {name} = {};", self.names % 4));
                let first = self.random.next(2) == 0;
                self.line(indent, &if first { "do {".to_string() } else { format!("while ({name} > 0) {{") });
                self.line(indent + 1, &format!("{name} = {name} - 1;"));
                self.loop_body(&name, depth, indent);
                self.line(indent, &if first { format!("}} while ({name} > 0);") } else { "}".to_string() });
            }
            10 => {
                let value = self.value(1);
                self.line(indent, &format!("switch ({value} & 3) {{"));
                for case in ["case 0:", "case 2:", "default:"] {
                    self.line(indent, case);
                    let value = self.value(1);
                    self.line(indent + 1, &format!("{target} += {value};"));
                    if self.random.next(2) == 0 {
                        self.line(indent + 1, "break;");
                    }
                }
                self.line(indent, "}");
            }
            _ => {
                let (condition, leave) = (self.value(1), self.random.pick(&["break;", "continue;", "return x;"]));
                let leave = if in_loop { leave } else { "return y;" };
                self.line(indent, &format!("if ({condition}) {{ {leave} }}"));
            }
        }
    }

    fn loop_body(&mut self, name: &str, depth: usize, indent: usize) {
        self.readable.push(name.to_string());
        self.block(depth - 1, true, indent + 1);
        self.readable.pop();
    }
}

fn answer(asm: &str) -> Option<i32> {
    let mut p = Pipeline::new(assemble(asm).expect("the assembly assembles"));
    p.run(100_000);
    (p.snapshot().halt?.kind == "complete").then(|| p.registers()[10] as i32)
}

fn same_answers(seeds: std::ops::Range<u64>) {
    let least = (seeds.end - seeds.start) * 8 / 10;
    let dump = std::env::var("TRANSLATE_DUMP").ok();
    let mut compared = 0;
    for seed in seeds {
        let mut random = Random(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15));
        let mut program = Program {
            random: &mut random,
            readable: ["x", "y", "u", "c"].map(String::from).to_vec(),
            writable: ["x", "y", "u", "c"].map(String::from).to_vec(),
            names: 0,
            text: String::new(),
        };
        for _ in 0..5 {
            program.statement(3, false, 1);
        }
        let body = program.text;
        let source = format!(
            "int mix(int p, unsigned int q) {{\n    if (p > 100) {{ return p - 1; }}\n    return p * 3 + (q >> 1);\n}}\n\
             int main() {{\n    int a[4] = {{1, -2, 2147483647, 40}};\n    int x = 5;\n    int y = -7;\n    unsigned int u = 9;\n    unsigned char c = 200;\n\
             {body}    return x ^ y ^ u ^ c ^ a[0] ^ a[1] ^ a[2] ^ a[3];\n}}\n"
        );
        let asm = c_to_asm(&source).unwrap_or_else(|e| panic!("{}: {}\n{source}", e.line, e.message));
        let Some(want) = answer(&asm) else { continue };
        let rust = c_to_rust(&source).unwrap_or_else(|e| panic!("{}: {}\n{source}", e.line, e.message));
        let back = rust_to_asm(&rust).unwrap_or_else(|e| panic!("{}: {}\n{source}\n{rust}", e.line, e.message));
        assert_eq!(answer(&back), Some(want), "{source}\n{rust}");
        // And from there to C and C++, which only have no wrapping_div.
        for (result, compile) in [(rust_to_c(&rust), c_to_asm as fn(&str) -> _), (rust_to_cpp(&rust), cpp_to_asm)] {
            match result {
                Ok(text) => {
                    let asm = compile(&text).unwrap_or_else(|e| panic!("{}: {}\n{rust}\n{text}", e.line, e.message));
                    assert_eq!(answer(&asm), Some(want), "{rust}\n{text}");
                }
                Err(e) => assert!(e.message.contains("wrapping_div"), "{}: {}\n{rust}", e.line, e.message),
            }
        }
        if let Some(folder) = &dump {
            std::fs::write(format!("{folder}/r{seed}.rs"), &rust).unwrap();
            std::fs::write(format!("{folder}/r{seed}.want"), want.to_string()).unwrap();
        }
        compared += 1;
    }
    assert!(compared >= least, "only {compared} programs had an answer to compare");
}

// In parts, which run next to each other.
#[test]
fn random_programs_1_give_the_same_answer_in_rust() {
    same_answers(1..250);
}

#[test]
fn random_programs_2_give_the_same_answer_in_rust() {
    same_answers(250..500);
}

#[test]
fn random_programs_3_give_the_same_answer_in_rust() {
    same_answers(500..750);
}

#[test]
fn random_programs_4_give_the_same_answer_in_rust() {
    same_answers(750..1000);
}
