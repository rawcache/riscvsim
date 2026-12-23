//! C with pointers, strings, globals, structs and the rest as C++: where the
//! two languages part, and that the answer stays the same.
//!
//! `TRANSLATE_DUMP=<folder>` writes the C++ down for a check with a compiler.

use sim_engine::{assemble, c_to_asm, c_to_cpp, Pipeline};

fn answer(c: &str) -> (i32, String) {
    let asm = c_to_asm(c).unwrap_or_else(|e| panic!("{}: {}\n{c}", e.line, e.message));
    let mut p = Pipeline::new(assemble(&asm).unwrap());
    p.run(1_000_000);
    assert_eq!(p.snapshot().halt.unwrap().kind, "complete", "{c}");
    (p.registers()[10] as i32, String::from_utf8_lossy(p.printed()).into_owned())
}

/// The C++ without what only C++ has, for the C compiler.
fn as_c(cpp: &str) -> String {
    let mut c = cpp.replace("std::", "").replace(" : int {", " {").replace("extern \"C\" ", "").replace("nullptr", "0").replace("(char *)\"", "\"");
    for header in ["stdio", "stdlib", "stdint", "string"] {
        c = c.replace(&format!("<c{header}>"), &format!("<{header}.h>"));
    }
    c.replace("Outer::", "").replace("{}", "{0}").replace("case (unsigned int)", "case ")
}

/// Translates, checks the answer, and looks for `parts` in the C++.
fn same(name: &str, c: &str, parts: &[&str]) {
    let cpp = c_to_cpp(c).unwrap_or_else(|e| panic!("{name}: {}: {}\n{c}", e.line, e.message));
    let want = answer(c);
    for part in parts {
        assert!(cpp.contains(part), "{name}: no {part:?} in\n{cpp}");
    }
    if let Some(folder) = std::env::var_os("TRANSLATE_DUMP") {
        let folder = std::path::Path::new(&folder);
        std::fs::write(folder.join(format!("{name}.cpp")), &cpp).unwrap();
        std::fs::write(folder.join(format!("{name}.cpp.want")), format!("{}{}", want.1, want.0)).unwrap();
    }
    assert_eq!(answer(&as_c(&cpp)), want, "{name}\n{cpp}");
}

fn refused(c: &str, line: usize, why: &str) {
    let e = c_to_cpp(c).expect_err(c);
    assert!(e.message.contains(why), "{c}: {}", e.message);
    assert_eq!(e.line, line, "{c}: {}", e.message);
}

#[test]
fn pointers_get_the_casts_c_does_not_ask_for() {
    same(
        "void_pointers",
        "int total(void *base, int n) {\n    int *p = base; // from void *\n    int s = 0;\n    for (int i = 0; i < n; i++) s += p[i];\n    return s;\n}\n\
         void *same(void *p) { return p; }\n\
         int main() {\n    int a[3] = {4, 5, 6};\n    void *v = a;\n    int *q;\n    q = same(v);\n    return total(a, 3) * 10 + *q;\n}\n",
        &["int *p = (int *)base; // from void *", "void *v = a;", "q = (int *)same(v);"],
    );
    same(
        "char_kinds",
        "int main() { char c = 200; unsigned char *p = &c; char *s = p; return *p + *s + (p == s); }",
        &["unsigned char *p = (unsigned char *)&c;", "char *s = (char *)p;", "(p == (unsigned char *)s)"],
    );
    same(
        "pointer_list",
        "int x = 3;\nint y = 4;\nint *both[2] = {&x, &y};\nint main() { void *v = &x; int *l[2] = {v, 0}; if (l[1] == 0) return *both[1] + *l[0]; return 0; }",
        &["{(int *)v, 0}"],
    );
}

#[test]
fn strings_are_constant_in_cpp() {
    same(
        "strings",
        "#include <stdio.h>\n#include <string.h>\n/* counts */\nint length(char *s) { int n = 0; while (s[n]) n++; return n; }\nchar *name = \"global\";\nchar *pick(int i) { if (i) return \"yes\"; return \"no\"; }\n\
         int main() {\n    char *s = \"hello\";\n    s = \"bye\";\n    char full[3] = \"abc\";\n    char more[8] = \"abc\";\n    printf(\"%s %s %d\\n\", s, pick(1), length(\"four\"));\n    puts(name);\n    putchar('x');\n    return full[2] + more[3] + length(pick(0));\n}\n",
        &["#include <cstdio>", "/* counts */", "(char *)\"hello\"", "s = (char *)\"bye\"", "full[3] = {'a', 'b', 'c'}", "more[8] = \"abc\"", "length((char *)\"four\")", "printf(\"%s %s %d\\n\"", "puts(name)", "return (char *)\"yes\";"],
    );
}

#[test]
fn enums_take_numbers_with_a_cast() {
    same(
        "enums",
        "enum Color { RED, GREEN, BLUE = 7 };\ntypedef enum { OFF, ON } Switch;\nenum Color next(enum Color c) { return c + 1; }\n\
         int main() {\n    enum Color c = 0;\n    Switch s = ON;\n    c++;\n    c += 2 | 1;\n    ++c;\n    c = next(c);\n    s = !s;\n    enum Color list[2] = {1, BLUE};\n    for (c = RED; c < BLUE; c++) s = c;\n    return c * 10 + s + list[0] + next(2);\n}\n",
        &["enum Color : int {", "enum : int { OFF, ON } Switch", "return (enum Color)(c + 1);", "c = (enum Color)0;", "    c = (enum Color)(c + 1);\n", "c = (enum Color)(c + (2 | 1));", "s = (Switch)!s;", "{(enum Color)1, BLUE}", "next((enum Color)2)"],
    );
    refused("enum E { A, B };\nint main() { enum E e = A;\nint old = e++;\nreturn old; }", 3, "old value of an enum");
}

#[test]
fn structs_lists_and_names_from_inside() {
    same(
        "structs",
        "struct Outer {\n    struct Inner { int a; int b; } in;\n    enum Kind { SMALL, LARGE } kind;\n    unsigned char raw[3];\n};\nstruct Inner spare = {1, 2};\n\
         struct Outer make(int n) {\n    struct Outer o = {{n, n + 1}, LARGE, {n, 2, 300 - 45}};\n    return o;\n}\n\
         int main() {\n    struct Outer o = make(5);\n    struct Outer flat = {1, 2, SMALL, 3, 4, 5};\n    struct Inner i = {.b = 8, .a = 9};\n    struct Inner far[4] = {[1] = {4, 1}, [3] = {6, 2}};\n    struct Inner *p = &o.in;\n    return o.in.b + p->a + spare.b + i.a * i.b + far[3].a + o.raw[2] + flat.raw[2] + (o.kind == LARGE);\n}\n",
        &["struct Outer::Inner spare", "Outer::LARGE, {(unsigned char)n, 2, 300 - 45}", "= {9, 8};", "{{}, {4, 1}, {}, {6, 2}}", "Outer::Inner *p"],
    );
    same(
        "same_name",
        "typedef struct Node Node;\nstruct Node { int v; Node *next; };\nint sum(Node *n) { int s = 0; while (n) { s += n->v; n = n->next; } return s; }\nint main() { Node a; Node b; a.v = 1; b.v = 2; a.next = &b; b.next = 0; return sum(&a); }",
        &["typedef struct Node Node;"],
    );
    refused("struct A { int x; };\ntypedef struct B A2;\ntypedef int A;\nint main() { struct A a; a.x = 1; return a.x; }", 3, "names both a type and");
}

#[test]
fn unions_only_when_one_member_is_used() {
    same("union_one", "union U { int i; char c; };\nint main() { union U a; union U b; a.c = 7; b = a; return b.c; }", &["a.c = 7;"]);
    same("union_first", "union U { int i; char c; };\nunion U g = {5};\nint main() { union U u = {.i = 9}; return g.i + u.i; }", &["union U u = {9};"]);
    same("union_later", "union U { int i; char c; };\nint main() {\n    union U u = {.c = 9};\n    return u.c;\n}", &["    union U u;\n    u.c = 9;\n"]);
    refused("union U { int i; char c; };\nint main() { union U u;\nu.i = 300;\nreturn u.c; }", 4, "reads the union member 'c', and line 3 writes 'i'");
    refused("union U { int i; char b[4]; };\nint main() { union U u; u.i = 3;\nchar *p = u.b; return *p; }", 3, "C++ only has the member that was written last");
    refused("union U { int i; short s; };\nint main() { union U u; u.i = 3;\nshort *p = (short *)&u; return *p; }", 3, "through a pointer to another type");
    refused("union U { int i; char c; };\nunion U g = {.c = 3};\nint main() { return g.c; }", 2, "through its first member only");
}

#[test]
fn names_that_cpp_keeps_for_itself_are_changed() {
    same(
        "names",
        "struct class { int new; struct class *this; };\nint delete(struct class *template) { return template->new; }\nint abs(int x) { if (x < 0) return -x; return x; }\n\
         int main() { struct class try; try.new = 6; try.this = &try; int and = delete(try.this); return and * abs(-7); }",
        &["struct riscvsim_class", "riscvsim_new", "riscvsim_abs(-7)"],
    );
}

#[test]
fn declarations_cpp_asks_for() {
    same(
        "later",
        "int g = 2;\nint main() { return twice(&g) + zero(); }\nint twice(int *p) { return *p * 2; }\nint zero() { return 0; }",
        &["int twice(int *p);\nint zero();\n\nint main()"],
    );
    same("no_return", "int *p;\nint f(int x) {\n    if (x) return 3;\n}\nint main() { return f(1); }", &["    return 0;\n}"]);
    refused("int *p;\nint f(int n) { if (n) return main(); return 1; }\nint main() { return 1; }", 2, "call its own main");
}

#[test]
fn switches_and_scopes() {
    same(
        "switch",
        "int g;\nint f(unsigned x) {\n    switch (x) {\n    case -1:\n        return 5;\n    case 1:;\n        int y = 3;\n        g += y;\n    case 2:\n        g += 10;\n        break;\n    default:\n        g = 100;\n    }\n    return g;\n}\nint main() { return f(1) + f(2) * 2 + f(-1); }",
        &["case (unsigned int)-1:", "    case 1: {;\n", "        g += y;\n    }\n    case 2:"],
    );
    refused("int g;\nint main() { int x = 1;\nswitch (x) { case 0:; int y = 3; g = y; break;\ncase 1: y = 4; g = y; }\nreturn g; }", 4, "not visible here");
    same(
        "loop_scope",
        "int g;\nint main() { for (int i = 0; i < 3; i++) { int i = 5; g += i; } return g; }",
        &["{ { int i = 5; g += i; } }"],
    );
}

#[test]
fn macros_and_sizes() {
    same(
        "macros",
        "#define N 3\n#define SQUARE(x) ((x) * (x))\nint a[N] = {1, 2, 3};\nint main() { int s = 0; for (int i = 0; i < N; i++) s += SQUARE(a[i]); return s + sizeof(a) / sizeof(a[0]); }",
        &["int a[3]"],
    );
    same("sizes", "int g = 1;\nint main() { return sizeof(g < 2) + sizeof(g) * 10; }", &["sizeof((int)(g < 2))"]);
}

#[test]
fn numbers_between_braces_do_not_narrow() {
    same(
        "narrow",
        "int g = 300;\nunsigned char c[3] = {1, 255, 'a'};\nint main() { int n = -2; short s[2] = {n, 5}; unsigned int u[2] = {n, 3}; unsigned int w = 7; return s[0] + (u[0] > 9) + c[1] + w; }",
        &["{(short)n, 5}", "{(unsigned int)n, 3}", "{1, 255, 'a'}"],
    );
}

#[test]
fn plain_programs_get_what_cpp_asks_for_as_well() {
    same("plain_later", "int main() { return f(2); }\nint f(int x) { return x + 1; }", &["int f(int x);\n\nint main()"]);
    same("plain_no_return", "int f(int x) { if (x) return 3; }\nint main() { return f(1); }", &["return 0; }\nint main()"]);
    same("plain_narrow", "int main() { int n = 300; unsigned char a[2] = {n, 1}; return a[0]; }", &["{(unsigned char)n, 1}"]);
    same("plain_size", "int main() { int s = sizeof(1 < 2); return s; }", &["sizeof((int)(1 < 2))"]);
    // `auto` would make this one unsigned.
    same("plain_auto", "int main() { unsigned int u = 4000000000u; int x = u; return x < 0; }", &["int x = u;"]);
}
