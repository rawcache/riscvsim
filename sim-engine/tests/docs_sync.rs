//! The docs page is generated from the same source of truth as the engine:
//! subset tables must match the constants word for word, and every limit
//! must be documented with its value.

use sim_engine::limits::*;
use sim_engine::*;

// Run J (C1): the subset tables and limits live on the Simulator guide page.
const DOCS_PATH: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../frontend/docs/simulator/index.html");

/// The docs page lives in `frontend/`, which only the full repository has.
/// When the crates are checked out on their own the file is absent and the
/// docs checks are skipped with a note; when the file exists they are fully
/// strict (any read error other than "not found" still fails).
fn docs() -> Option<String> {
    match std::fs::read_to_string(DOCS_PATH) {
        Ok(s) => Some(s),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            eprintln!("note: skipping docs check, frontend/docs/simulator/index.html not present (crates-only checkout)");
            None
        }
        Err(e) => panic!("frontend/docs/simulator/index.html: {e}"),
    }
}

fn decode(s: &str) -> String {
    s.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&amp;", "&")
}

fn cell(html: &str, attr: &str) -> String {
    let start = html.find(attr).unwrap_or_else(|| panic!("missing {attr}")) + attr.len();
    let end = html[start..].find('<').unwrap() + start;
    decode(&html[start..end])
}

#[test]
fn subset_tables_match_the_constants() {
    let Some(html) = docs() else { return };
    for (lang, supported, unsupported) in [
        ("c", C_SUBSET_SUPPORTED, C_SUBSET_UNSUPPORTED),
        ("cpp", CPP_SUBSET_SUPPORTED, CPP_SUBSET_UNSUPPORTED),
        ("rust", RUST_SUBSET_SUPPORTED, RUST_SUBSET_UNSUPPORTED),
    ] {
        assert_eq!(cell(&html, &format!("data-subset-supported=\"{lang}\">")), supported, "{lang}");
        assert_eq!(cell(&html, &format!("data-subset-unsupported=\"{lang}\">")), unsupported, "{lang}");
    }
}

#[test]
fn every_limit_is_documented_with_its_value() {
    let Some(html) = docs() else { return };
    for (name, value) in [
        ("MAX_SOURCE_BYTES", MAX_SOURCE_BYTES as u64),
        ("MAX_LINE_LENGTH", MAX_LINE_LENGTH as u64),
        ("MAX_NESTING_DEPTH", MAX_NESTING_DEPTH as u64),
        ("MAX_STRUCT_BYTES", MAX_STRUCT_BYTES as u64),
        ("MAX_LABELS", MAX_LABELS as u64),
        ("MAX_STRING_LITERAL_BYTES", MAX_STRING_LITERAL_BYTES as u64),
        ("MAX_INSTRUCTIONS", MAX_INSTRUCTIONS as u64),
        ("MAX_DATA_BYTES", MAX_DATA_BYTES as u64),
        ("DEFAULT_STEP_LIMIT", DEFAULT_STEP_LIMIT),
    ] {
        let text = cell(&html, &format!("data-limit=\"{name}\">"));
        assert!(text.starts_with(&value.to_string()), "{name}: docs say {text:?}, engine says {value}");
    }
}

fn c64(src: &str) -> Result<String, String> {
    c_to_asm64(src).map_err(|e| e.message)
}

/// One program per construct the C subset list names as supported.
#[test]
fn every_listed_c_construct_compiles() {
    let constructs = [
        ("char, short, int, long, long long", "int main() { char a = 1; short b = 2; long c = 3; long long d = 4; unsigned e = 5; return a + b + c + d + e; }"),
        ("casts & sizeof", "int main() { return (unsigned char)300 + sizeof(int); }"),
        ("character literals", "int main() { return 'a'; }"),
        ("local variables & fixed arrays", "int main() { int a[3] = {1, 2, 3}; int x = a[2]; return x; }"),
        ("pointers: & and *, arithmetic scaled by element size, arrays decay to pointers, pointer parameters & results", "int *at(int *a, int i) { return a + i; } int main() { int a[3] = {1, 2, 3}; int x = 0; int *p = &x; *p = *at(a, 2); return x; }"),
        ("globals with constant initializers", "int g = 4; int t[2] = {1, 2}; int main() { return g + t[1]; }"),
        ("string literals (read-only data)", "int main() { char *s = \"hi\"; return s[1]; }"),
        ("enums & typedef", "typedef enum { A = 2, B } E; typedef int Num; int main() { E e = B; Num n = A; int a[B]; a[0] = e + n; return a[0]; }"),
        ("structs & unions: nesting, arrays, pointers & ->, copies, {...} and .member initializers, by-value arguments & results", "struct P { int x; int y[2]; }; union U { int i; char c; }; struct P make(struct P p) { struct P *q = &p; q->x++; return p; } int main() { struct P a = {.x = 1, {2, 3}}; struct P b = make(a); union U u = {4}; return b.x + b.y[1] + u.i; }"),
        ("arithmetic, comparisons, bitwise & compound assignment, && || !", "int main() { int x = 5; x <<= 1; x ^= 3; return (x > 2 && !0) || x % 2; }"),
        ("if/else", "int main() { if (1) { return 1; } else { return 2; } }"),
        ("while/for/do-while", "int main() { int i = 0; while (i < 2) i++; for (; i < 4; i++) {} do { i++; } while (i < 6); return i; }"),
        ("switch with fallthrough", "int main() { int r = 0; switch (1) { case 1: r++; case 2: r++; break; default: r = 9; } return r; }"),
        ("break/continue (also continue inside switch)", "int main() { int s = 0; for (int i = 0; i < 9; i++) { if (i == 5) break; if (i % 2) continue; switch (i) { case 2: continue; } s += i; } return s; }"),
        ("block scopes & shadowing", "int i = 9; int main() { int s = 0; for (int i = 0; i < 2; i++) s += i; for (int i = 0; i < 3; i++) { int s2 = i; s += s2; } { int i = 4; s += i; } return s + i; }"),
        ("void functions & (void) parameter lists", "int g = 0; void set(int v) { if (v < 0) return; g = v; } int get(void) { return g; } int main() { set(3); return get(); }"),
        ("pointer casts, void * & pointer-width integer casts", "int main() { int x = 7; void *v = &x; long a = (long)v; char *c = (char *)a; return *(int *)c + *c; }"),
        ("functions (up to 7 integer args)", "int f(int a, int b, int c, int d, int e, int g, int h) { return a + h; } int main() { return f(1, 2, 3, 4, 5, 6, 7); }"),
        ("prototypes without a body call hand-written assembly (psABI)", "int ext(int x);\nint main() { return ext(1); }"),
        ("recursion", "int f(int n) { return n < 2 ? n : f(n - 1) + f(n - 2); } int main() { return 0; }"),
        ("#include of stdio.h", "#include <stdio.h>\n#include <stdlib.h>\n#include <stdint.h>\n#include <stdbool.h>\n#include <string.h>\nint main() { return EXIT_SUCCESS; }"),
        ("printing with printf (%d", "#include <stdio.h>\nint main() { printf(\"%d %i %u %x %c %s %% %ld %lld\\n\", 1, 2, 3u, 4, 65, \"text\", 5L, 6LL); puts(\"a\"); putchar(66); return 0; }"),
        ("#define/#undef/#if/#ifdef", "#define A 1\n#undef A\n#ifndef A\n#if 1\nint main() { return 0; }\n#endif\n#endif\n"),
    ];
    for (name, src) in constructs {
        if name == "recursion" {
            // the ternary operator is not part of the subset; use if instead
            let src = "int f(int n) { if (n < 2) { return n; } return f(n - 1) + f(n - 2); } int main() { return f(10); }";
            assert!(c64(src).is_ok(), "{name}");
            continue;
        }
        assert!(c64(src).is_ok(), "listed construct '{name}' does not compile: {:?}", c64(src).err());
        assert!(C_SUBSET_SUPPORTED.contains(name.split(',').next().unwrap()), "{name} not in the list");
    }
}

/// One program per construct the C subset list names as unsupported; each
/// must fail with a clear message (never a wrong program).
#[test]
fn every_listed_unsupported_c_construct_is_rejected_clearly() {
    let constructs = [
        ("function pointers & pointers to arrays", "int main() { int (*f)(int); return 0; }", "function pointers"),
        ("bit-fields, flexible array members, anonymous members & function pointers in structs", "struct P { int x : 3; }; int main() { return 0; }", "bit-fields"),
        ("bit-fields, flexible array members, anonymous members & function pointers in structs", "struct P { int n; int d[]; }; int main() { return 0; }", "flexible array members"),
        ("bit-fields, flexible array members, anonymous members & function pointers in structs", "struct P { union { int a; }; }; int main() { return 0; }", "anonymous struct and union members"),
        ("bit-fields, flexible array members, anonymous members & function pointers in structs", "struct P { int (*f)(int); }; int main() { return 0; }", "function pointers inside structs"),
        ("variable-length arrays", "int main() { int n = 2; int a[n]; return 0; }", "variable-length arrays"),
        ("floats & other decimal numbers", "int main() { float f = 1; return 0; }", "floating point"),
        ("goto", "int main() { goto end; end: return 0; }", "goto"),
        ("other headers", "#include <math.h>\nint main() { return 0; }", "#include"),
        ("scanf & all other library functions", "#include <stdlib.h>\nint main() { return abs(1); }", "abs from stdlib.h"),
        ("scanf & all other library functions", "#include <stdio.h>\nint main() { int x = 0; scanf(\"%d\", &x); return x; }", "scanf from stdio.h"),
        ("widths in printf, such as %5d", "#include <stdio.h>\nint main() { printf(\"%5d\", 3); return 0; }", "%5d sets a width"),
        ("floats & other decimal numbers", "#include <stdio.h>\nint main() { printf(\"%f\", 3); return 0; }", "decimal point"),
    ];
    for (name, src, needle) in constructs {
        assert!(C_SUBSET_UNSUPPORTED.contains(name), "{name} not in the unsupported list");
        let err = c64(src).expect_err(name);
        assert!(err.to_lowercase().contains(needle), "{name}: {err}");
    }
    let err = c_to_asm("int main() { long long x = 1; return x; }").unwrap_err().message;
    assert!(C_SUBSET_UNSUPPORTED.contains("64-bit integers on RV32") && err.contains("RV32"), "{err}");
    let err = c_to_rust("enum E { A };\nint main() { return A; }").unwrap_err().message;
    assert!(C_SUBSET_UNSUPPORTED.contains("to Rust: structs, unions, enums, typedefs, pointers") && err.contains("'enum'"), "{err}");
    let err = cpp_to_rust("struct P { int x; };\nint main() { return 0; }").unwrap_err().message;
    assert!(RUST_SUBSET_UNSUPPORTED.contains("C and C++ enums, structs & unions") && err.contains("to Rust"), "{err}");
    let err = c64("int main() { return printf(1); }").unwrap_err();
    assert!(err.contains("add #include <stdio.h>"), "{err}");
    let err = c64("int main() { return missing(1); }").unwrap_err();
    assert!(err.contains("no standard library"), "{err}");
}

/// The lists also say what goes on to another language. One program per claim.
#[test]
fn every_listed_translation_holds() {
    let printing = "#include <stdio.h>\nint main() { printf(\"%d\\n\", 3); puts(\"a\"); putchar(66); return 0; }";
    assert!(C_SUBSET_SUPPORTED.contains("to C++: also structs, unions, enums, typedefs, pointers, globals & text"));
    for src in [
        printing,
        "struct P { int x; };\nint main() { struct P p = {3}; return p.x; }",
        "union U { int i; char c; };\nint main() { union U u; u.i = 3; return u.i; }",
        "enum E { A = 1, B };\nint main() { enum E e = B; return e; }",
        "typedef int Num;\nint main() { Num n = 3; return n; }",
        "int main() { int x = 3; int *p = &x; return *p; }",
        "int g = 4;\nint main() { return g; }",
        "int main() { char *s = \"hi\"; return s[0]; }",
    ] {
        assert!(c_to_cpp(src).is_ok(), "{src}: {:?}", c_to_cpp(src).err());
    }
    assert!(C_SUBSET_UNSUPPORTED.contains("to C++: reading a union member other than the one written last"));
    assert!(c_to_cpp("union U { int i; char c; };\nint main() { union U u; u.i = 3; return u.c; }").is_err());

    assert!(C_SUBSET_SUPPORTED.contains("to Rust: also unsigned types & all for loops"));
    for src in [
        printing,
        "int main() { unsigned x = 5; unsigned short y = 1; unsigned char z = 3; return x + y + z; }",
        "int main() { int s = 0; for (int i = 10; i > 0; i -= 3) { if (i == 4) continue; s += i; } return s; }",
    ] {
        assert!(c_to_rust(src).is_ok(), "{src}: {:?}", c_to_rust(src).err());
    }
    for src in [
        "typedef int Num;\nint main() { Num n = 3; return n; }",
        "int main() { int x = 3; int *p = &x; return *p; }",
        "int main() { char *s = \"hi\"; return s[0]; }",
        "int g = 4;\nint main() { return g; }",
        "int main() { long x = 5; return x; }",
        "#include <stdbool.h>\nint main() { bool b = true; return b; }",
        "#include <stdio.h>\nint main() { printf(\"%x\", 3); return 0; }",
        "int main() { int a[3]; a[0] = 1; return a[0]; }",
        "int main() { int x; if (1) x = 2; return x; }",
    ] {
        assert!(c_to_rust(src).is_err(), "{src}");
    }
}

#[test]
fn listed_printing_in_cpp_and_rust_compiles_and_the_rest_is_refused() {
    let headers = "#include <iostream>\n#include <cstdio>\n#include <cstdlib>\n#include <cstdint>\n#include <cstring>\n";
    assert!(CPP_SUBSET_SUPPORTED.contains("std::cout, std::endl, printf, puts & putchar"));
    let cpp = |body: &str| cpp_to_asm64(&format!("{headers}int main() {{ {body} return 0; }}")).map_err(|e| e.message);
    assert_eq!(cpp("std::cout << \"a\" << 3 << std::endl; printf(\"%d\", 3); puts(\"a\"); putchar(66);").err(), None);
    for (item, body) in [
        ("std::string", "std::string s = \"a\";"),
        ("std::cin", "int x = 0; std::cin >> x;"),
        ("widths in printf, such as %5d", "printf(\"%5d\", 3);"),
        ("decimal numbers", "std::cout << 1.5;"),
    ] {
        assert!(CPP_SUBSET_UNSUPPORTED.contains(item), "{item} not in the list");
        assert!(cpp(body).is_err(), "{item}");
    }
    assert!(cpp_to_asm64("#include <string>\nint main() { return 0; }").is_err());

    assert!(RUST_SUBSET_SUPPORTED.contains("println! & print!"));
    let rust = |body: &str| rust_to_asm64(&format!("fn main() {{ {body} }}")).map_err(|e| e.message);
    for ty in ["u32", "i16", "u16", "i8", "u8"] {
        assert_eq!(rust(&format!("let n: {ty} = 5; println!(\"{{}}\", n);")).err(), None, "{ty}");
    }
    assert_eq!(rust("let s = \"hi\"; let c = 'a'; println!(\"{} {s}\", c); print!(\"b\");").err(), None);
    for (item, body) in [
        ("String", "let s = String::from(\"a\");"),
        ("decimal numbers", "println!(\"{}\", 1.5);"),
        ("{:5}", "println!(\"{:5}\", 7);"),
        ("{:?}", "println!(\"{:?}\", 7);"),
        ("other macros", "let v = vec![1];"),
    ] {
        assert!(RUST_SUBSET_UNSUPPORTED.contains(item), "{item} not in the list");
        assert!(rust(body).is_err(), "{item}");
    }
}
