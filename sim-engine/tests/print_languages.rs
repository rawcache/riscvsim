//! Printing in C, C++ and Rust: what the compiled programs print, what is
//! refused, and printing carried from one language to another.

use sim_engine::{
    assemble, assemble64, c_to_asm, c_to_asm64, c_to_cpp, c_to_rust, cpp_to_asm, cpp_to_asm64, cpp_to_c, cpp_to_rust, rust_to_asm,
    rust_to_asm64, rust_to_c, rust_to_cpp, Pipeline, Pipeline64, TranslateError,
};

const HELLO_C: &str = "#include <stdio.h>\n\nint main() {\n    int age = 20;\n    printf(\"Hello!\\n\");\n    printf(\"Next year you will be %d.\\n\", age + 1);\n    return 0;\n}\n";
const HELLO_CPP: &str = "#include <iostream>\nusing namespace std;\n\nint main() {\n    int age = 20;\n    cout << \"Hello!\" << endl;\n    cout << \"Next year you will be \" << age + 1 << \".\\n\";\n    return 0;\n}\n";
const HELLO_RUST: &str = "fn main() {\n    let age = 20;\n    println!(\"Hello!\");\n    println!(\"Next year you will be {}.\", age + 1);\n}\n";
const HELLO_ASM: &str = ".data\nhello: .string \"Hello!\\nNext year you will be \"\nend: .string \".\\n\"\n.text\nli t0, 20\nla a0, hello\nli a7, 4\necall\naddi a0, t0, 1\nli a7, 1\necall\nla a0, end\nli a7, 4\necall\nli a0, 0\nli a7, 10\necall\n";
const HELLO: &str = "Hello!\nNext year you will be 21.\n";

type Compiler = fn(&str) -> Result<String, TranslateError>;

/// The compilers for RV32 and RV64.
fn compilers(language: &str) -> (Compiler, Compiler) {
    match language {
        "c" => (c_to_asm, c_to_asm64),
        "cpp" => (cpp_to_asm, cpp_to_asm64),
        _ => (rust_to_asm, rust_to_asm64),
    }
}

fn run32(asm: &str) -> (String, i32) {
    let mut p = Pipeline::new(assemble(asm).unwrap_or_else(|e| panic!("{e:?}\n{asm}")));
    assert!(p.run(2_000_000), "still running\n{asm}");
    let snap = p.snapshot();
    let halt = snap.halt.unwrap();
    assert_eq!(serde_json::to_value(&halt.kind).unwrap(), "complete", "{}\n{asm}", halt.message);
    (snap.printed, p.registers()[10] as i32)
}

fn run64(asm: &str) -> (String, i32) {
    let mut p = Pipeline64::new(assemble64(asm).unwrap_or_else(|e| panic!("{e:?}\n{asm}")));
    assert!(p.run(2_000_000), "still running\n{asm}");
    let snap = p.snapshot();
    let halt = snap.halt.unwrap();
    assert_eq!(serde_json::to_value(&halt.kind).unwrap(), "complete", "{}\n{asm}", halt.message);
    (snap.printed, p.registers()[10] as i32)
}

/// Runs a program at both widths and expects this text and answer.
fn prints(language: &str, source: &str, text: &str, answer: i32) {
    let (narrow, wide) = compilers(language);
    let asm = narrow(source).unwrap_or_else(|e| panic!("line {}: {}\n{source}", e.line, e.message));
    assert_eq!(run32(&asm), (text.to_string(), answer), "RV32\n{source}\n{asm}");
    let asm = wide(source).unwrap_or_else(|e| panic!("line {}: {}\n{source}", e.line, e.message));
    assert_eq!(run64(&asm), (text.to_string(), answer), "RV64\n{source}\n{asm}");
}

/// A C program that is one `main` with these lines.
fn c(lines: &str) -> String {
    format!("#include <stdio.h>\nint main() {{\n{lines}\nreturn 0;\n}}\n")
}

fn cpp(lines: &str) -> String {
    format!("#include <iostream>\nint main() {{\n{lines}\nreturn 0;\n}}\n")
}

fn rust(lines: &str) -> String {
    format!("fn main() {{\n{lines}\n}}\n")
}

fn refuses(language: &str, source: &str, line: usize, says: &str) {
    let (narrow, wide) = compilers(language);
    for compile in [narrow, wide] {
        let error = compile(source).map(|_| ()).unwrap_err();
        assert!(error.message.contains(says), "{source}\n{}", error.message);
        assert_eq!(error.line, line, "{source}\n{}", error.message);
    }
}

#[test]
fn hello_is_the_same_everywhere() {
    prints("c", HELLO_C, HELLO, 0);
    prints("cpp", HELLO_CPP, HELLO, 0);
    prints("rust", HELLO_RUST, HELLO, 0);
    assert_eq!(run32(HELLO_ASM), (HELLO.into(), 0));
    assert_eq!(run64(HELLO_ASM), (HELLO.into(), 0));
}

#[test]
fn numbers_characters_and_text_in_c() {
    prints("c", &c("printf(\"%d %i %d\\n\", -5, 0, -2147483647 - 1);"), "-5 0 -2147483648\n", 0);
    prints("c", &c("unsigned int u = 0; u = u - 1; printf(\"%u %x %d\", u, u, u);"), "4294967295 ffffffff -1", 0);
    prints("c", &c("char c = 'A'; printf(\"%c%c%c\", c, c + 1, 'x'); putchar(c); putchar('\\n');"), "ABxA\n", 0);
    prints("c", &c("printf(\"100%% \\\"a\\\\b\\\"\\t|\\n\");"), "100% \"a\\b\"\t|\n", 0);
    prints("c", &c("printf(\"\"); puts(\"\"); puts(\"text\");"), "\ntext\n", 0);
    prints("c", &c("char name[4] = \"Ada\"; char *p = name; printf(\"%s, %s, %s!\\n\", name, p, \"you\"); puts(p);"), "Ada, Ada, you!\nAda\n", 0);
    prints("c", &c("printf(\"a # b; c, d: %d\\n\", 1);"), "a # b; c, d: 1\n", 0);
    prints("c", &c("short s = -3; unsigned char b = 200; printf(\"%d %d\", s, b);"), "-3 200", 0);
}

#[test]
fn long_values_print_on_rv64() {
    let source = c("long a = 5000000000; long long b = -5000000000; printf(\"%ld %lld\\n\", a, b);");
    assert_eq!(run64(&c_to_asm64(&source).unwrap()).0, "5000000000 -5000000000\n");
    assert!(c_to_asm(&c("long a = 5; printf(\"%ld\", a);")).unwrap_err().message.contains("64-bit program"));
    let wrong = c_to_asm64(&c("long a = 5; printf(\"%d\", a);")).unwrap_err();
    assert!(wrong.message.contains("use %ld"), "{}", wrong.message);
    let wrong = c_to_asm64(&c("printf(\"%ld\", 5);")).unwrap_err();
    assert!(wrong.message.contains("use %d"), "{}", wrong.message);
}

#[test]
fn cout_prints_by_type() {
    prints("cpp", &cpp("char c = 'b'; bool yes = true; std::cout << 1 << ' ' << c << 'c' << yes << (1 > 2) << \"\\n\" << std::endl;"), "1 bc10\n\n", 0);
    prints("cpp", &cpp("unsigned int u = 0; u = u - 1; std::cout << u << \" \" << -7 << \" \" << 'a' + 1 << \" \" << (1 << 3);"), "4294967295 -7 98 8", 0);
    prints("cpp", &cpp("printf(\"%d%%\\n\", 50); std::printf(\"%c\\n\", 'z');"), "50%\nz\n", 0);
}

#[test]
fn rust_prints_by_type() {
    prints(
        "rust",
        &rust("let name = \"Ada\"; let c = 'x'; let ok = 3 > 2; let n = -4;\nprint!(\"{name} {} {{{n}}} \", c);\nprintln!(\"{} {} {}\", ok, !ok, \"end\");\nprintln!();"),
        "Ada x {-4} true false end\n\n",
        0,
    );
    prints("rust", "fn next(c: char) -> bool { return c == 'b'; }\nfn main() -> i32 {\n    println!(\"{}\", next('b'));\n    return 6;\n}\n", "true\n", 6);
    prints("rust", "fn main() {\n    let mut i = 0;\n    while i < 3 { print!(\"{i} \"); i += 1; if i == 2 { return; } }\n}\n", "0 1 ", 0);
}

#[test]
fn printing_in_loops_and_self_calling_functions_changes_nothing() {
    prints("c", "#include <stdio.h>\nint main() {\n    int sum = 0;\n    for (int i = 1; i <= 4; i++) {\n        sum += i * i;\n        printf(\"%d: %d\\n\", i, sum);\n    }\n    return sum;\n}\n", "1: 1\n2: 5\n3: 14\n4: 30\n", 30);
    let fact = "#include <stdio.h>\nint fact(int n) {\n    printf(\"fact(%d)\\n\", n);\n    if (n < 2) return 1;\n    int rest = fact(n - 1);\n    printf(\"%d * %d\\n\", n, rest);\n    return n * rest;\n}\nint main() {\n    int answer = 1000 + fact(4) * 2;\n    printf(\"answer %d\\n\", answer);\n    return answer;\n}\n";
    let text = "fact(4)\nfact(3)\nfact(2)\nfact(1)\n2 * 1\n3 * 2\n4 * 6\nanswer 1048\n";
    prints("c", fact, text, 1048);
    prints("rust", "fn down(n: i32) -> i32 {\n    println!(\"{n}\");\n    if n == 0 { return 7; }\n    return down(n - 1) + 1;\n}\nfn main() -> i32 { return 100 + down(2); }\n", "2\n1\n0\n", 109);
    prints("cpp", "#include <iostream>\nint down(int n) {\n    std::cout << n << std::endl;\n    if (n == 0) return 7;\n    return down(n - 1) + 1;\n}\nint main() { return 100 + down(2); }\n", "2\n1\n0\n", 109);
}

#[test]
fn values_are_worked_out_when_the_language_says() {
    // printf and println! first work out every value, std::cout one by one.
    let f = "int f() { printf(\"f \"); return 3; }\nint main() {\n";
    prints("c", &format!("#include <stdio.h>\n{f}printf(\"a %d %d\\n\", f(), 4);\nreturn 0;\n}}\n"), "f a 3 4\n", 0);
    prints("cpp", &format!("#include <iostream>\n{f}std::cout << \"a \" << f() << 4 << \"\\n\";\nreturn 0;\n}}\n"), "a f 34\n", 0);
    prints("cpp", &cpp("int i = 1; std::cout << i << (i = 5) << i;"), "155", 0);
}

#[test]
fn unsigned_values_survive_the_calls_after_them() {
    let source = "#include <stdio.h>\nunsigned int f(int x) { return x - 10; }\nint main() { printf(\"%u %x %d\\n\", f(3), f(4), f(5)); return 0; }\n";
    prints("c", source, "4294967289 fffffffa -5\n", 0);
}

#[test]
fn text_is_left_alone_by_macros_and_comments() {
    let source = "#include <stdio.h>\n#include <stdlib.h>\n#define N 3\nint main() {\n    printf(\"NULL N // no comment /* x */ # %d\\n\"\n           \"next, line: %d\\n\", N, 4);\n    return EXIT_SUCCESS;\n}\n";
    prints("c", source, "NULL N // no comment /* x */ # 3\nnext, line: 4\n", 0);
    let wide = sim_engine::rv32_to_rv64(&c_to_asm(source).unwrap()).unwrap();
    assert_eq!(run64(&wide).0, "NULL N // no comment /* x */ # 3\nnext, line: 4\n");
}

#[test]
fn headers_bring_their_names() {
    let source = "#include <stdint.h>\n#include <stdbool.h>\n#include <stdlib.h>\n#include <string.h>\n#include <stdio.h>\nbool big(int32_t n) { return n; }\nint main(void) {\n    uint8_t small = 300;\n    bool ok = 5;\n    int *p = NULL;\n    if (p == NULL && ok == true) printf(\"%d %d %d\\n\", small, ok, big(7));\n    return EXIT_SUCCESS;\n}\n";
    prints("c", source, "44 1 1\n", 0);
    prints("c", "#include <stdio.h>\nint main() { return 4; }\n", "", 4);
    // A function of the program's own may have the name of a library one.
    prints("c", "int abs(int x) { if (x < 0) return -x; return x; }\nint main() { return abs(-3); }\n", "", 3);
    prints("c", "int puts(int x) { return x + 1; }\nint main() { return puts(3); }\n", "", 4);
}

#[test]
fn what_is_refused_says_what_to_write() {
    for (lines, says) in [
        ("printf(\"%5d\", 1);", "widths are not supported; write %d"),
        ("printf(\"%.2f\", 1);", "decimal point"),
        ("printf(\"%f\", 1);", "use whole numbers and %d"),
        ("printf(\"%d %d\", 1);", "has 2 places for a value, but it gets 1 value"),
        ("printf(\"hi\", 1);", "has 0 places"),
        ("int n = 1; printf(n);", "must be fixed text"),
        ("printf(\"5%\");", "write %%"),
        ("printf(\"%s\", 5);", "use %d"),
        ("printf(\"%d\", \"five\");", "use %s"),
        ("int n = printf(\"hi\");", "result of printf cannot be used"),
        ("if (printf(\"hi\")) { }", "result of printf cannot be used"),
        ("int x = 1; int *p = &x; printf(\"%d\", p);", "address"),
        ("int n; scanf(\"%d\", &n);", "scanf from stdio.h"),
        ("putchar(\"a\");", "single quotes"),
        ("printf(\"a\") + 1;", "on a line of its own"),
    ] {
        refuses("c", &c(lines), 3, says);
    }
    refuses("c", "int main() {\n    printf(\"hi\");\n    return 0;\n}\n", 2, "add #include <stdio.h>");
    // A forgotten semicolon is only that.
    refuses("c", "#include <stdio.h>\nint main() {\n    printf(\"a\")\n    return 0;\n}\n", 4, "expected ';'");
    refuses("c", "#include <stdio.h>\n#include <math.h>\nint main() { return 0; }\n", 2, "math.h");
    refuses("c", "#include <iostream>\nint main() { return 0; }\n", 1, "C++ header");
    refuses("c", "#include <string.h>\nint main() {\n    return strlen(\"abc\");\n}\n", 3, "strlen from string.h");
    for (lines, says) in [
        ("std::cout << 1 < 2;", "parentheses"),
        ("std::cin >> 2;", "std::cin"),
        ("cout << 1;", "write std::cout"),
        ("int x = std::endl;", "std::endl"),
        ("std::string s;", "std::string"),
    ] {
        refuses("cpp", &cpp(lines), 3, says);
    }
    refuses("cpp", "int main() {\n    std::cout << 1;\n    return 0;\n}\n", 2, "add #include <iostream>");
    for (lines, says) in [
        ("println!(\"{:?}\", 1);", "write {} or"),
        ("println!(\"{} {}\", 1);", "has 2 places"),
        ("println!(5);", "must be text in quotes"),
        ("println!(\"{\");", "write {{"),
        ("let mut name = \"a\";", "without mut"),
        ("panic!(\"a\");", "macros are not supported"),
        ("let a = \"a\"; let b = a;", "'a' is text"),
        ("println!(\"{missing}\");", "missing"),
    ] {
        refuses("rust", &rust(lines), 2, says);
    }
}

/// Translates, and expects the result to print and answer the same.
fn carries(from: &str, to: &str, translate: Compiler, source: &str) -> String {
    let (narrow, _) = compilers(from);
    let expected = run32(&narrow(source).unwrap_or_else(|e| panic!("line {}: {}\n{source}", e.line, e.message)));
    let translated = translate(source).unwrap_or_else(|e| panic!("{from} to {to}, line {}: {}\n{source}", e.line, e.message));
    prints(to, &translated, &expected.0, expected.1);
    translated
}

#[test]
fn printing_goes_from_language_to_language() {
    let in_c = "#include <stdio.h>\nint twice(int n) { return n * 2; }\nint main() {\n    for (int i = 0; i < 3; i++) {\n        printf(\"{%d} %d%%\\n\", i, twice(i));\n    }\n    puts(\"done\");\n    putchar('!');\n    return 0;\n}\n";
    for source in [HELLO_C, in_c] {
        let there = carries("c", "cpp", c_to_cpp, source);
        assert!(there.contains("std::cout << ") && there.contains("#include <iostream>"), "{there}");
        carries("cpp", "c", cpp_to_c, &there);
        let there = carries("c", "rust", c_to_rust, source);
        assert!(there.contains("println!(") && there.contains("fn main() {"), "{there}");
        carries("rust", "c", rust_to_c, &there);
        carries("rust", "cpp", rust_to_cpp, &there);
    }
    let there = carries("c", "cpp", c_to_cpp, &c("int n = 255; printf(\"%x %c\\n\", n, n - 190);"));
    assert!(there.contains("printf(\"%x %c\\n\", n, ") && there.contains("#include <cstdio>"), "{there}");
    let there = carries("cpp", "c", cpp_to_c, &cpp("char c = 'a'; bool b = true; unsigned int u = 7; std::cout << c << b << u << std::endl;"));
    assert!(there.contains("printf(\"%c%d%u\\n\", c, b, u);"), "{there}");
    carries("cpp", "rust", cpp_to_rust, &cpp("bool b = true; int n = 3; std::cout << b << \" \" << n << 'x' << std::endl;"));
    let there = carries("rust", "c", rust_to_c, &rust("let ok = true; let c = 'q'; println!(\"{} {} {}\", 1, ok, c);"));
    assert!(there.contains("printf(\"true\");") && there.contains("char c = 'q';"), "{there}");
    carries("rust", "cpp", rust_to_cpp, &rust("let ok = true; let c = 'q'; println!(\"{} {} {}\", 1, ok, c);"));
    carries("rust", "cpp", rust_to_cpp, &rust("let tab = '\\t'; let q = '\\''; println!(\"a{}b{q}{}\", tab, '\\\\');"));
    let even = "fn even(n: i32) -> bool { return n % 2 == 0; }\nfn main() { println!(\"{} {}\", 7, even(7)); }\n";
    carries("rust", "c", rust_to_c, even);
    carries("rust", "cpp", rust_to_cpp, even);
}

#[test]
fn printing_that_would_change_is_refused() {
    let error = c_to_rust(&c("int n = 65; printf(\"%c\\n\", n);")).unwrap_err();
    assert!(error.message.contains("%c"), "{}", error.message);
    assert!(c_to_rust(&c("int n = 65; printf(\"%x\\n\", n);")).is_err());
    let order = "#include <iostream>\nint f() { std::cout << \"f\"; return 1; }\nint main() { std::cout << \"a\" << f(); return 0; }\n";
    assert!(cpp_to_c(order).unwrap_err().message.contains("order"));
    assert!(cpp_to_rust(order).unwrap_err().message.contains("order"));
    let loud = "fn even(n: i32) -> bool { println!(\"?\"); return n % 2 == 0; }\nfn main() { println!(\"{} {}\", 7, even(7)); }\n";
    prints("rust", loud, "?\n7 false\n", 0);
    assert!(rust_to_c(loud).unwrap_err().message.contains("order"));
}

/// Ten programs, compared with the C, C++ and Rust compilers of this
/// computer when they are there.
#[test]
fn real_compilers_print_the_same() {
    let programs = [
        ("c", HELLO_C.to_string()),
        ("c", c("for (int i = -2; i < 3; i++) printf(\"%d %x %u|\", i, i, i);")),
        ("c", c("char s[6] = \"hello\"; for (int i = 0; s[i]; i++) { putchar(s[i] - 32); } puts(s); printf(\"%s%%%c\\n\", s, s[0]);")),
        ("c", "#include <stdio.h>\nint fib(int n) { if (n < 2) return n; return fib(n - 1) + fib(n - 2); }\nint main() { printf(\"%d %d %d\\n\", fib(5), fib(7), -2147483647 - 1); return 0; }\n".into()),
        ("cpp", HELLO_CPP.to_string()),
        ("cpp", cpp("char c = 'k'; bool b = false; int i = 3; std::cout << c << b << i * 2 << (i > 2) << 'x' << -i << std::endl;")),
        ("cpp", cpp("unsigned int u = 4000000000u; std::cout << u << \" \" << (1 << 4) << \" \" << 'a' + 1 << \"\\n\";")),
        ("rust", HELLO_RUST.to_string()),
        ("rust", rust("let name = \"Ada\"; let c = 'x'; let n = -4; println!(\"{name}{c} {{{n}}} {} {}%\", n < 0, n * n);")),
        ("rust", "fn down(n: i32) -> i32 { println!(\"{n}\"); if n == 0 { return 7; } return down(n - 1) + 1; }\nfn main() { let a = down(3); print!(\"{}\\n\", a); }\n".into()),
    ];
    let folder = std::env::temp_dir().join(format!("print-languages-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let mut compared = 0;
    for (i, (language, source)) in programs.iter().enumerate() {
        let compiler = match *language {
            "c" => "cc",
            "cpp" => "c++",
            _ => "rustc",
        };
        let (file, program) = (folder.join(format!("p{i}.{}", if *language == "rust" { "rs" } else { language })), folder.join(format!("p{i}")));
        std::fs::write(&file, source).unwrap();
        let Ok(built) = std::process::Command::new(compiler).arg(&file).arg("-o").arg(&program).output() else { continue };
        assert!(built.status.success(), "{source}\n{}", String::from_utf8_lossy(&built.stderr));
        let output = std::process::Command::new(&program).output().unwrap();
        prints(language, source, &String::from_utf8(output.stdout).unwrap(), 0);
        compared += 1;
    }
    std::fs::remove_dir_all(&folder).unwrap();
    println!("{compared} programs compared with real compilers");
}

/// Lifts RISC-V to C and expects the C to print and answer the same.
fn lifts(asm: &str) -> String {
    let expected = run32(asm);
    let lifted = sim_engine::lift_to_c(asm, &sim_engine::LiftOptions::default()).unwrap_or_else(|e| panic!("line {}: {}\n{asm}", e.line, e.message));
    assert!(lifted.complete, "{:?}\n{}", lifted.warnings, lifted.c);
    // The lifted C keeps RV32 addresses in ints, so it is RV32 C.
    let again = c_to_asm(&lifted.c).unwrap_or_else(|e| panic!("line {}: {}\n{}", e.line, e.message, lifted.c));
    assert_eq!(run32(&again), expected, "{}", lifted.c);
    lifted.c
}

#[test]
fn risc_v_prints_become_printf() {
    let hello = lifts(HELLO_ASM);
    assert!(hello.starts_with("#include <stdio.h>\n\nint main"), "{hello}");
    assert!(hello.contains("printf(\"Hello!\\nNext year you will be \");"), "{hello}");
    assert!(hello.contains("printf(\"%d\", "), "{hello}");
    for source in [
        HELLO_C.to_string(),
        "#include <stdio.h>\nint fact(int n) {\n    printf(\"%d%%\\n\", n);\n    if (n < 2) return 1;\n    return n * fact(n - 1);\n}\nint main() {\n    for (int i = 1; i < 4; i++) {\n        printf(\"%d! = %d\\n\", i, fact(i));\n        putchar('A' + i);\n    }\n    return fact(3);\n}\n".into(),
        c("unsigned int u = 0; u = u - 1; printf(\"%u %x\\n\", u, u);"),
    ] {
        lifts(&c_to_asm(&source).unwrap());
    }
    // The last print is the last line: the program ends right after it.
    lifts("li a0, 5\nli a7, 1\necall\n");
    // Text that the program changes first is printed from memory.
    let changed = lifts(".data\nt: .string \"abcdefg\"\n.text\nla t0, t\nli t1, 88\nsb t1, 0(t0)\nla a0, t\nli a7, 4\necall\nli a0, 0\nli a7, 10\necall\n");
    assert!(changed.contains("printf(\"%s\", (char *)t);"), "{changed}");
}

#[test]
fn an_uncertain_ecall_is_not_lifted() {
    let asm = ".data\nn: .word 1\n.text\nla t0, n\nlw a7, 0(t0)\nli a0, 3\necall\nli a7, 10\necall\n";
    let error = sim_engine::lift_to_c(asm, &sim_engine::LiftOptions::default()).map(|_| ()).unwrap_err();
    assert!(error.message.contains("not certain") && error.line == 7, "line {}: {}", error.line, error.message);
    let wide = sim_engine::asm64_to_c(HELLO_ASM).unwrap();
    assert!(wide.contains("printf(\"%ld\", a0);") && wide.contains("printf(\"%s\", (char *)a0);") && wide.contains("return a0;"), "{wide}");
}
