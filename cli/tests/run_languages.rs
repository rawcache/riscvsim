//! `riscvsim run` on C, C++ and Rust files, and every printing command when
//! its reader goes away.

use std::path::PathBuf;
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};

const SUM_C: &str = "#include <stdio.h>\n\nint main() {\n    int sum = 0;\n    for (int i = 1; i <= 5; i++) sum += i;\n    printf(\"%d\\n\", sum);\n    return sum;\n}\n";
const SUM_CPP: &str = "#include <iostream>\n\nint main() {\n    int sum = 0;\n    for (int i = 1; i <= 5; i++) sum += i;\n    std::cout << sum << std::endl;\n    return sum;\n}\n";
const SUM_RS: &str = "fn main() -> i32 {\n    let mut sum = 0;\n    for i in 1..=5 {\n        sum += i;\n    }\n    println!(\"{}\", sum);\n    return sum;\n}\n";
const PRINT_RS: &str = "fn main() {\n    println!(\"{}\", 15);\n}\n";

struct Folder(PathBuf);

impl Folder {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!("riscvsim-languages-{}-{n}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        Folder(dir)
    }
    fn command(&self, args: &[&str]) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_riscvsim"));
        c.args(args)
            .current_dir(&self.0)
            .env("RISCVSIM_NO_UPDATE_CHECK", "1")
            .env("NO_COLOR", "1")
            .env("COLUMNS", "80")
            .env("LANG", "en_US.UTF-8")
            .env_remove("LC_ALL")
            .env_remove("CLICOLOR_FORCE")
            .stdin(Stdio::null());
        c
    }
    /// Save `source` as `name` and run riscvsim there.
    fn with(&self, name: &str, source: &str, args: &[&str]) -> (String, String, i32) {
        std::fs::write(self.0.join(name), source).unwrap();
        let Output { status, stdout, stderr } = self.command(args).output().unwrap();
        (String::from_utf8(stdout).unwrap(), String::from_utf8(stderr).unwrap(), status.code().unwrap_or(-1))
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn every_language_runs_in_one_step() {
    let dir = Folder::new();
    for (name, source, label, ending) in [
        ("sum.c", SUM_C, "C", "main returned 15"),
        ("sum.cpp", SUM_CPP, "C++", "main returned 15"),
        ("sum.cc", SUM_CPP, "C++", "main returned 15"),
        ("sum.cxx", SUM_CPP, "C++", "main returned 15"),
        ("sum.rs", SUM_RS, "Rust", "The program ended with 15"),
    ] {
        let (out, err, code) = dir.with(name, source, &["run", name, "--expect", "a0=15"]);
        assert_eq!(code, 0, "{name}: {err}");
        let first = out.lines().next().unwrap();
        assert!(first.starts_with(&format!("✓ {name} · {label} · ")) && first.ends_with(" instructions · RV32IM 5-stage pipeline"), "{first}");
        assert!(out.contains(&format!("\nIt printed:\n15\n\n{ending}\n\n  reg ")), "{out}");
        assert_eq!(out.matches(ending).count(), 1, "said once: {out}");
        assert!(out.ends_with("\n✓ a0 = 15\n"), "{out}");
        let (out, _, code) = dir.with(name, source, &["run", name, "--expect", "a0=16"]);
        assert!(code == 1 && out.contains("a0 expected 16, got 15"), "{name}: {out}");

        let (out, err, code) = dir.with(name, source, &["run", name, "--xlen=64", "--verbose", "--watch", "a0"]);
        assert_eq!(code, 0, "{name}: {err}");
        assert!(out.contains("RV64IM 5-stage pipeline") && out.contains("RV64 program complete") && out.contains(ending), "{out}");
        let (out, _, code) = dir.with(name, source, &["run", name, "--limit", "5"]);
        assert!(code == 1 && out.contains("step limit reached after 5 cycles") && !out.contains(ending), "{out}");
    }
    // A Rust main without a number has none to report.
    let (out, _, code) = dir.with("print.rs", PRINT_RS, &["run", "print.rs"]);
    assert!(code == 0 && out.contains("It printed:\n15\n") && !out.contains("ended with"), "{out}");
}

#[test]
fn json_has_the_same_fields_for_every_language() {
    let dir = Folder::new();
    let fields = |text: &str| -> Vec<String> {
        let value: serde_json::Value = serde_json::from_str(text).unwrap_or_else(|e| panic!("{e}: {text}"));
        value.as_object().unwrap().keys().cloned().collect()
    };
    let (asm, _, _) = dir.with("one.s", "addi t0, zero, 1\n", &["run", "one.s", "--json"]);
    let (broken, _, _) = dir.with("bad.s", "addd t0, zero, 1\n", &["run", "bad.s", "--json"]);
    for (name, source) in [("sum.c", SUM_C), ("sum.cpp", SUM_CPP), ("sum.rs", SUM_RS)] {
        for width in [&["run", name, "--json"][..], &["run", name, "--json", "--xlen=64"]] {
            let (out, _, code) = dir.with(name, source, width);
            assert_eq!((code, fields(&out)), (0, fields(&asm)), "{name}");
            assert!(out.contains("\"printed\": \"15\\n\""), "{out}");
        }
        // The line in an error is the person's own.
        let wrong = source.replace("sum = 0;", "sum = 0; int");
        let (out, _, code) = dir.with(name, &wrong, &["run", name, "--json"]);
        assert_eq!((code, fields(&out)), (1, fields(&broken)), "{name}");
        let line = wrong.lines().position(|l| l.contains("; int")).unwrap() + 1;
        let value: serde_json::Value = serde_json::from_str(&out).unwrap();
        let said = value["line"].as_u64().unwrap() as usize;
        assert!(said == line || said == line + 1, "{name}: line {said}, wanted {line}: {out}");
    }
}

#[test]
fn an_error_is_the_one_translate_gives() {
    let dir = Folder::new();
    for (name, from, source, line) in [
        ("bad.c", "c", "int main() {\n    int a = 5;\n    float b = 1.5;\n    return a;\n}\n", 3),
        ("bad.cpp", "cpp", "int main() {\n    int a = 5;\n    float b = 1.5;\n    return a;\n}\n", 3),
        ("bad.rs", "rust", "fn main() -> i32 {\n    let v: f64 = 1.0;\n    return 0;\n}\n", 2),
    ] {
        let (out, run, code) = dir.with(name, source, &["run", name]);
        let (_, translate, _) = dir.with(name, source, &["translate", "--from", from, "--to", "rv32", name]);
        assert_eq!((out.as_str(), code), ("", 1), "{name}");
        assert_eq!(run, translate, "{name}");
        assert!(run.contains(&format!("--> {name}:{line}")), "{run}");
    }
    // A program that stops while it runs names its own line too.
    let wild = "int main() {\n    int a = 1;\n    int *p = &a;\n    p = p + 100000000;\n    return *p;\n}\n";
    let (out, _, code) = dir.with("wild.c", wild, &["run", "wild.c"]);
    assert!(code == 1 && out.contains("✗ line 5: memory access out of bounds"), "{out}");
}

#[test]
fn a_64_bit_program_gets_64_bit_registers_unless_a_width_is_asked_for() {
    let dir = Folder::new();
    let wide = "int main() {\n    long long x = 5000000000;\n    return x / 1000000000;\n}\n";
    let (out, _, code) = dir.with("wide.c", wide, &["run", "wide.c"]);
    assert!(code == 0 && out.contains("RV64IM") && out.contains("main returned 5"), "{out}");
    let (_, err, code) = dir.with("wide.c", wide, &["run", "wide.c", "--xlen=32"]);
    assert!(code == 1 && err.contains("--> wide.c:2"), "{err}");
}

#[test]
fn an_unknown_ending_is_risc_v_with_a_hint_for_other_languages() {
    let dir = Folder::new();
    for (source, hint) in [
        (SUM_C, "This looks like C. Name the file .c to run it as C.\n"),
        (SUM_CPP, "This looks like C++. Name the file .cpp to run it as C++.\n"),
        (SUM_RS, "This looks like Rust. Name the file .rs to run it as Rust.\n"),
    ] {
        let (_, err, code) = dir.with("prog.txt", source, &["run", "prog.txt"]);
        assert!(code == 1 && err.ends_with(hint) && err.matches("This looks like").count() == 1, "{err}");
        // The ending says RISC-V, so there is nothing to guess.
        let (_, err, _) = dir.with("prog.s", source, &["run", "prog.s"]);
        assert!(!err.contains("This looks like"), "{err}");
    }
    let (out, _, code) = dir.with("prog.txt", "addi t0, zero, 1\n", &["run", "prog.txt"]);
    assert!(code == 0 && out.starts_with("✓ prog.txt · 1 instruction · RV32IM"), "{out}");
    let (_, err, _) = dir.with("prog.txt", "addi t0, zero, 1\naddd t0, t0, t0\n", &["run", "prog.txt"]);
    assert!(err.contains("prog.txt:2") && !err.contains("This looks like"), "{err}");
}

/// The reader is gone before the first line is printed, which is the worst
/// case of `| head`.
#[cfg(unix)]
#[test]
fn commands_stop_quietly_when_the_reader_goes_away() {
    let dir = Folder::new();
    std::fs::write(dir.0.join("sum.c"), SUM_C).unwrap();
    std::fs::write(dir.0.join("sum.s"), "addi t0, zero, 10\n".repeat(400)).unwrap();
    for args in [
        &["run", "sum.s", "--verbose"][..],
        &["run", "sum.c", "--json"],
        &["translate", "--from", "c", "--to", "rv32", "sum.c"],
        &["demo"],
        &["demo", "--list"],
        &["--help"],
        &["serve", "--help"],
        &[],
    ] {
        let mut child = dir.command(args).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
        drop(child.stdout.take());
        let out = child.wait_with_output().unwrap();
        let err = String::from_utf8_lossy(&out.stderr);
        assert_eq!(err, "", "riscvsim {args:?}");
        assert_ne!(out.status.code(), Some(101), "riscvsim {args:?} crashed");
    }
}
