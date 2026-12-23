//! Printing in C, C++ and Rust: `printf`, `puts`, `putchar`, `std::cout`,
//! `println!` and `print!`. A print is one statement, `Stmt::Print`, made of
//! fixed text and values. It compiles to the print calls of `crate::print`,
//! and only uses `a0` and `a7` on top of the temporaries of an expression.

use super::*;

#[derive(Debug, Clone)]
pub(super) struct Print {
    pub(super) items: Vec<Item>,
    /// All values are worked out before anything is printed (`printf`,
    /// `println!`). `std::cout` goes through its values one by one.
    pub(super) first: bool,
    pub(super) line: usize,
}

#[derive(Debug, Clone)]
pub(super) enum Item {
    Text(Vec<u8>),
    Value(Expr, Shown),
}

/// How a value is shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Shown {
    /// The way its type says (`std::cout`, `{}`).
    Natural,
    Int,
    Unsigned,
    Hex,
    Char,
    /// `%ld` or `%lld`.
    Long(&'static str),
    /// The text a `char` pointer points to.
    Text,
}

/// One value between the parentheses of a print.
enum Arg {
    Text(Vec<u8>),
    Value(Expr),
}

fn err(line: usize, message: impl Into<String>) -> TranslateError {
    TranslateError::new(line, message)
}

impl Print {
    pub(super) fn new(first: bool, line: usize) -> Self {
        Print { items: Vec::new(), first, line }
    }

    pub(super) fn values(&self) -> impl Iterator<Item = &Expr> {
        self.items.iter().filter_map(|item| match item {
            Item::Value(e, _) => Some(e),
            Item::Text(_) => None,
        })
    }

    pub(super) fn values_mut(&mut self) -> impl Iterator<Item = &mut Expr> {
        self.items.iter_mut().filter_map(|item| match item {
            Item::Value(e, _) => Some(e),
            Item::Text(_) => None,
        })
    }

    fn text(&mut self, bytes: &[u8]) {
        if let Some(Item::Text(before)) = self.items.last_mut() {
            before.extend_from_slice(bytes);
        } else if !bytes.is_empty() {
            self.items.push(Item::Text(bytes.to_vec()));
        }
    }

    fn value(&mut self, value: Expr, shown: Shown) {
        match value {
            // One known character is text.
            Expr::Num(n, _, _) if shown == Shown::Char => self.text(&[n as u8]),
            Expr::Num(n, ScalarType::Int(IntTy { bits: 8, .. }), _) if shown == Shown::Natural => self.text(&[n as u8]),
            value => self.items.push(Item::Value(value, shown)),
        }
    }

    /// Fills in a `printf` format.
    fn printf(format: &[u8], args: Vec<Arg>, line: usize) -> Result<Print, TranslateError> {
        let mut print = Print::new(true, line);
        let given = args.len();
        let mut args = args.into_iter();
        let (mut at, mut places) = (0, 0);
        while at < format.len() && format[at] != 0 {
            let plain = format[at..].iter().position(|b| matches!(b, b'%' | 0)).unwrap_or(format.len() - at);
            print.text(&format[at..at + plain]);
            at += plain;
            if format.get(at) != Some(&b'%') {
                continue;
            }
            let rest = &format[at + 1..];
            let long = rest.iter().take_while(|b| **b == b'l').count();
            let shown = match (long, rest.get(long)) {
                (0, Some(b'%')) => {
                    print.text(b"%");
                    at += 2;
                    continue;
                }
                (0, Some(b'd' | b'i')) => Shown::Int,
                (0, Some(b'u')) => Shown::Unsigned,
                (0, Some(b'x')) => Shown::Hex,
                (0, Some(b'c')) => Shown::Char,
                (0, Some(b's')) => Shown::Text,
                (1, Some(b'd' | b'i')) => Shown::Long("%ld"),
                (2, Some(b'd' | b'i')) => Shown::Long("%lld"),
                _ => return Err(unknown_place(rest, line)),
            };
            at += long + 2;
            places += 1;
            match (args.next(), shown) {
                (None, _) => {}
                (Some(Arg::Text(text)), Shown::Text) => print.text(until_zero(&text)),
                (Some(Arg::Text(_)), _) => {
                    return Err(err(line, "this place in the printf text is for a number or a character, but it gets text: use %s for text"))
                }
                (Some(Arg::Value(e)), _) => print.value(e, shown),
            }
        }
        if places != given {
            return Err(wrong_number("printf", places, given, line));
        }
        Ok(print)
    }

    /// Fills in the text of a `println!` or `print!`.
    fn braces(format: &[u8], args: Vec<Arg>, named: impl Fn(&str) -> Arg, line: usize) -> Result<Print, TranslateError> {
        let mut print = Print::new(true, line);
        let given = args.len();
        let mut args = args.into_iter();
        let (mut at, mut places) = (0, 0);
        while at < format.len() {
            let c = format[at];
            if matches!(c, b'{' | b'}') && format.get(at + 1) == Some(&c) {
                print.text(&[c]);
                at += 2;
                continue;
            }
            match c {
                b'{' => {
                    let Some(end) = format[at..].iter().position(|b| *b == b'}') else {
                        return Err(err(line, "a { in the text has no } after it: write {{ to print a {"));
                    };
                    let name = String::from_utf8_lossy(&format[at + 1..at + end]).into_owned();
                    let is_name = name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
                        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
                    let arg = if name.is_empty() {
                        places += 1;
                        args.next()
                    } else if is_name {
                        Some(named(&name))
                    } else {
                        return Err(err(line, format!("unsupported: the text has {{{name}}} in it; write {{}} or the name of a variable, as in {{count}}")));
                    };
                    match arg {
                        Some(Arg::Text(text)) => print.text(&text),
                        Some(Arg::Value(e)) => print.value(e, Shown::Natural),
                        None => {}
                    }
                    at += end + 1;
                }
                b'}' => return Err(err(line, "a } in the text has no { before it: write }} to print a }")),
                _ => {
                    print.text(&[c]);
                    at += 1;
                }
            }
        }
        if places != given {
            return Err(wrong_number("println!", places, given, line));
        }
        Ok(print)
    }
}

fn wrong_number(name: &str, places: usize, given: usize, line: usize) -> TranslateError {
    let count = |n: usize| if n == 1 { "1 value".to_string() } else { format!("{n} values") };
    let place = if places == 1 { "place" } else { "places" };
    err(line, format!("the text of this {name} has {places} {place} for a value, but it gets {}", count(given)))
}

/// What to say about a `%` place that is not supported.
fn unknown_place(rest: &[u8], line: usize) -> TranslateError {
    let end = rest.iter().position(|b| b.is_ascii_alphabetic() && !matches!(b, b'l' | b'h' | b'z' | b'j' | b't' | b'L'));
    let Some(end) = end.filter(|end| rest[..*end].iter().all(|b| b.is_ascii_graphic())) else {
        return err(line, "a % in the printf text needs a letter after it, as in %d: write %% to print a percent sign");
    };
    let place = String::from_utf8_lossy(&rest[..=end]).into_owned();
    let letter = rest[end] as char;
    let bare = place.trim_start_matches(|c: char| !c.is_ascii_alphabetic());
    let instead = match letter {
        'f' | 'F' | 'e' | 'E' | 'g' | 'G' | 'a' | 'A' => "prints a number with a decimal point, and those are not supported; use whole numbers and %d".into(),
        _ if bare.len() < place.len() && matches!(letter, 'd' | 'i' | 'u' | 'x' | 'c' | 's') => {
            format!("sets a width, and widths are not supported; write %{bare}")
        }
        'X' => "is not supported; use %x, which prints small letters".into(),
        'p' => "is not supported; use %x with a number".into(),
        'u' | 'x' if bare.starts_with('l') => "is not supported; use %ld or %lld".into(),
        _ => "is not supported; use %d, %u, %x, %c or %s".into(),
    };
    err(line, format!("unsupported: %{place} {instead}"))
}

fn until_zero(text: &[u8]) -> &[u8] {
    &text[..text.iter().position(|b| *b == 0).unwrap_or(text.len())]
}

/// Headers that may be included, and whether only C++ has them.
const HEADERS: [(&str, bool); 10] = [
    ("stdio.h", false),
    ("stdlib.h", false),
    ("stdint.h", false),
    ("stdbool.h", false),
    ("string.h", false),
    ("iostream", true),
    ("cstdio", true),
    ("cstdlib", true),
    ("cstdint", true),
    ("cstring", true),
];

/// The header an `#include` line names, or why it cannot be included.
pub(super) fn header(rest: &str, cpp: bool, line: usize) -> Result<&'static str, TranslateError> {
    let rest = rest.trim();
    let name = rest
        .strip_prefix('<')
        .and_then(|r| r.split_once('>'))
        .or_else(|| rest.strip_prefix('"').and_then(|r| r.split_once('"')))
        .filter(|(name, after)| !name.is_empty() && after.trim().is_empty())
        .map(|(name, _)| name.trim());
    let Some(name) = name else {
        return Err(err(line, "#include needs the name of a header, as in #include <stdio.h>"));
    };
    match HEADERS.iter().find(|(known, _)| *known == name) {
        Some((known, only_cpp)) if cpp || !only_cpp => Ok(known),
        Some(_) => Err(err(line, format!("unsupported: #include <{name}> is a C++ header, and this program is C; use #include <stdio.h> and printf"))),
        None => Err(err(
            line,
            format!(
                "unsupported: #include <{name}> is not available here; use only {}",
                if cpp { "iostream, cstdio, cstdlib, cstdint and cstring" } else { "stdio.h, stdlib.h, stdint.h, stdbool.h and string.h" }
            ),
        )),
    }
}

/// Names a header defines that the compiler can treat as plain replacements.
pub(super) fn header_macros(header: &str, cpp: bool) -> &'static [(&'static str, &'static str)] {
    match header {
        "stdint.h" | "cstdint" => &[
            ("int8_t", "signed char"),
            ("uint8_t", "unsigned char"),
            ("int16_t", "short"),
            ("uint16_t", "unsigned short"),
            ("int32_t", "int"),
            ("uint32_t", "unsigned int"),
            ("int64_t", "long long"),
            ("uint64_t", "unsigned long long"),
            ("INT32_MAX", "2147483647"),
            ("INT32_MIN", "(-2147483647 - 1)"),
            ("UINT32_MAX", "4294967295u"),
        ],
        "stdbool.h" if !cpp => &[("true", "1"), ("false", "0")],
        "stdlib.h" | "cstdlib" => &[("NULL", "0"), ("EXIT_SUCCESS", "0"), ("EXIT_FAILURE", "1"), ("size_t", "unsigned long")],
        "stdio.h" | "string.h" | "cstdio" | "cstring" => &[("NULL", "0"), ("size_t", "unsigned long")],
        _ => &[],
    }
}

/// Functions of these headers that are known by name but not supported.
const LIBRARY: [(&str, &[&str]); 3] = [
    (
        "stdio.h",
        &[
            "scanf", "sscanf", "fscanf", "fprintf", "sprintf", "snprintf", "vprintf", "getchar", "getc", "fgetc", "gets", "fgets",
            "putc", "fputc", "fputs", "fopen", "fclose", "fflush", "fread", "fwrite", "perror",
        ],
    ),
    (
        "stdlib.h",
        &[
            "malloc", "calloc", "realloc", "free", "exit", "abort", "atoi", "atol", "strtol", "strtoul", "rand", "srand", "abs",
            "labs", "div", "qsort", "bsearch", "system", "getenv",
        ],
    ),
    (
        "string.h",
        &[
            "strlen", "strcpy", "strncpy", "strcat", "strncat", "strcmp", "strncmp", "strchr", "strrchr", "strstr", "strtok",
            "strdup", "memcpy", "memmove", "memset", "memcmp", "memchr",
        ],
    ),
];

fn unused(name: &str) -> String {
    format!("the result of {name} cannot be used, so write {name} on a line of its own")
}

const PRINTERS: [&str; 3] = ["printf", "puts", "putchar"];

impl Parser {
    fn has_header(&self, names: &[&str]) -> bool {
        self.headers.iter().any(|h| names.contains(h))
    }

    /// Does the program itself have a function with this name?
    fn is_own_function(&self, name: &str) -> bool {
        self.toks.windows(3).any(|w| {
            matches!(&w[1].tok, Tok::Ident(n) if n == name)
                && w[2].tok == Tok::Sym("(")
                && (matches!(&w[0].tok, Tok::Kw(k) if !matches!(*k, "return" | "else" | "do" | "case"))
                    || (w[0].tok == Tok::Sym("*") && self.pointers && self.declares(name)))
        })
    }

    /// `char *name(` at the start of a line of declarations.
    fn declares(&self, name: &str) -> bool {
        let depth = |at: usize| {
            self.toks[..at].iter().fold(0i32, |d, t| match t.tok {
                Tok::Sym("{") => d + 1,
                Tok::Sym("}") => d - 1,
                _ => d,
            })
        };
        self.toks.iter().enumerate().any(|(i, t)| matches!(&t.tok, Tok::Ident(n) if n == name) && depth(i) == 0)
    }

    /// Names the first library function the program calls and does not have.
    pub(super) fn check_library(&self) -> Result<(), TranslateError> {
        let cpp = self.headers.iter().any(|h| HEADERS.contains(&(h, true)));
        for pair in self.toks.windows(2) {
            let (Tok::Ident(name), Tok::Sym("(")) = (&pair[0].tok, &pair[1].tok) else { continue };
            if PRINTERS.contains(&name.as_str()) {
                if !self.has_header(&["stdio.h", "cstdio", "iostream"]) && !self.is_own_function(name) {
                    return Err(err(pair[0].line, format!("to use {name}, add #include <stdio.h> as the first line")));
                }
                continue;
            }
            let Some((header, _)) = LIBRARY.iter().find(|(_, names)| names.contains(&name.as_str())) else { continue };
            if !self.is_own_function(name) {
                let header = match cpp {
                    true => format!("c{}", header.trim_end_matches(".h")),
                    false => header.to_string(),
                };
                return Err(err(
                    pair[0].line,
                    format!("unsupported: this program uses {name} from {header}; of the functions in the headers, use only printf, puts and putchar"),
                ));
            }
        }
        Ok(())
    }

    fn is_printer(&self, name: &str) -> bool {
        PRINTERS.contains(&name) && *self.peek2() == Tok::Sym("(") && !self.is_own_function(name)
    }

    /// The message for a print inside an expression.
    pub(super) fn print_as_value(&self, name: &str, line: usize) -> Option<TranslateError> {
        if PRINTERS.contains(&name) && *self.peek() == Tok::Sym("(") && !self.is_own_function(name) {
            return Some(err(line, unused(name)));
        }
        let std = self.has_header(&["using namespace std"]);
        match name {
            "std::cout" => Some(err(line, "std::cout can only start a statement, as in std::cout << 5")),
            "std::endl" => Some(err(line, "std::endl can only be used after <<, as in std::cout << std::endl")),
            "cout" | "endl" if self.next_is_stream() && !std => {
                Some(err(line, format!("write std::{name}, because this program has no using namespace std")))
            }
            "cin" => Some(err(line, "programs here cannot read input with std::cin; put the value in the program instead")),
            _ => None,
        }
    }

    fn next_is_stream(&self) -> bool {
        matches!(self.peek(), Tok::Sym("<<" | ";"))
    }

    /// Does a print start here?
    #[inline(never)]
    pub(super) fn print_ahead(&self) -> bool {
        let Tok::Ident(name) = self.peek() else { return false };
        name == "std::cout"
            || (name == "cout" && self.has_header(&["using namespace std"]) && *self.peek2() == Tok::Sym("<<"))
            || self.is_printer(name)
    }

    /// `printf(...);`, `std::cout << ...;` and their kind.
    #[inline(never)]
    pub(super) fn parse_print(&mut self, line: usize) -> Result<Stmt, TranslateError> {
        let name = match self.next() {
            Tok::Ident(name) if !name.ends_with("cout") => name,
            _ => return self.parse_cout(line).map(Stmt::Print),
        };
        let mut args = self.parse_print_args()?;
        if matches!(self.peek(), Tok::Sym(sym) if !matches!(*sym, ";" | "}" | "{")) {
            return Err(err(line, unused(&name)));
        }
        self.expect_sym(";")?;
        let first = if args.is_empty() { None } else { Some(args.remove(0)) };
        let print = match (name.as_str(), first) {
            ("printf", Some(Arg::Text(format))) => Print::printf(&format, args, line)?,
            ("printf", Some(_)) => {
                return Err(err(line, "unsupported: the first thing in printf must be fixed text in quotes; to print a value, write printf(\"%d\", value)"))
            }
            ("puts" | "putchar", Some(arg)) if args.is_empty() => {
                let mut print = Print::new(true, line);
                match (name.as_str(), arg) {
                    ("puts", Arg::Text(text)) => print.text(until_zero(&text)),
                    ("puts", Arg::Value(e)) => print.value(e, Shown::Text),
                    (_, Arg::Value(e)) => print.value(e, Shown::Char),
                    (_, Arg::Text(_)) => return Err(err(line, "putchar prints one character in single quotes, as in putchar('A'); use puts or printf for text")),
                }
                if name == "puts" {
                    print.text(b"\n");
                }
                print
            }
            ("printf", None) => return Err(err(line, "printf needs text to print, as in printf(\"Hello!\\n\")")),
            (_, given) => return Err(err(line, format!("{name} takes 1 value, but it gets {}", args.len() + usize::from(given.is_some())))),
        };
        if print.items.iter().any(|item| matches!(item, Item::Value(_, Shown::Text))) {
            self.mark_memory(line);
        }
        Ok(Stmt::Print(print))
    }

    /// The values between parentheses; the opening one is next.
    fn parse_print_args(&mut self) -> Result<Vec<Arg>, TranslateError> {
        self.expect_sym("(")?;
        let mut args = Vec::new();
        if self.eat_sym(")") {
            return Ok(args);
        }
        loop {
            args.push(match (self.peek().clone(), self.peek2()) {
                (Tok::Str(text), Tok::Sym("," | ")")) => {
                    self.next();
                    Arg::Text(text)
                }
                _ => Arg::Value(self.parse_expr()?),
            });
            if self.eat_sym(")") {
                return Ok(args);
            }
            self.expect_sym(",")?;
        }
    }

    fn parse_cout(&mut self, line: usize) -> Result<Print, TranslateError> {
        if !self.has_header(&["iostream"]) {
            return Err(err(line, "to use std::cout, add #include <iostream> as the first line"));
        }
        let std = self.has_header(&["using namespace std"]);
        let above_shift = binary_operator(&Tok::Sym("<<")).map_or(0, |(_, prec)| prec + 1);
        let mut print = Print::new(false, line);
        self.expect_sym("<<")?;
        loop {
            let alone = matches!(self.peek2(), Tok::Sym("<<" | ";"));
            match self.peek().clone() {
                Tok::Str(text) if alone => {
                    self.next();
                    print.text(until_zero(&text));
                }
                Tok::Char(c) if alone => {
                    self.next();
                    print.text(&[c as u8]);
                }
                Tok::Ident(name) if alone && (name == "std::endl" || (name == "endl" && std)) => {
                    self.next();
                    print.text(b"\n");
                }
                _ => {
                    let value = self.parse_binary(above_shift)?;
                    print.value(value, Shown::Natural);
                }
            }
            if self.eat_sym(";") {
                return Ok(print);
            }
            if *self.peek() != Tok::Sym("<<") {
                return Err(err(self.line(), format!("expected << or ; after a value in std::cout, found {}: put a comparison or an assignment in parentheses", show(self.peek()))));
            }
            self.next();
        }
    }
}

impl RustParser {
    /// Does `println!` or `print!` start here?
    #[inline(never)]
    pub(super) fn macro_print_ahead(&self) -> bool {
        *self.parser.peek2() == Tok::Sym("!") && matches!(self.parser.peek(), Tok::Ident(name) if name == "println" || name == "print")
    }

    /// `println!(...)` or `print!(...)`.
    #[inline(never)]
    pub(super) fn parse_macro_print(&mut self) -> Result<Stmt, TranslateError> {
        let line = self.parser.line();
        let name = match self.parser.next() {
            Tok::Ident(name) => name,
            other => return Err(err(line, format!("expected println or print, found {}", show(&other)))),
        };
        self.parser.next();
        let mut args = Vec::new();
        self.expect_sym("(")?;
        while !self.eat_sym(")") {
            args.push(match (self.parser.peek().clone(), self.parser.peek2()) {
                (Tok::Str(text), Tok::Sym("," | ")")) => {
                    self.parser.next();
                    Arg::Text(text)
                }
                (Tok::Ident(name), Tok::Sym("," | ")")) if self.texts.contains_key(&name) => {
                    self.parser.next();
                    Arg::Text(self.texts[&name].clone())
                }
                (Tok::Ident(name), Tok::Sym("=")) => {
                    return Err(err(line, format!("unsupported: this gives a value a name inside the print; declare {name} with let on the line before, and write {{{name}}} in the text")))
                }
                _ => {
                    let value = self.parser.parse_expr()?;
                    self.validate_expr(&value)?;
                    Arg::Value(value)
                }
            });
            if !matches!(self.parser.peek(), Tok::Sym(")")) {
                self.expect_sym(",")?;
            }
        }
        if !self.eat_sym(";") && !matches!(self.parser.peek(), Tok::Sym("}")) {
            return Err(err(line, format!("the result of {name}! cannot be used: end the line with a semicolon")));
        }
        let format = if args.is_empty() { Arg::Text(Vec::new()) } else { args.remove(0) };
        let Arg::Text(format) = format else {
            return Err(err(line, format!("the first thing in {name}! must be text in quotes; to print a value, write {name}!(\"{{}}\", value)")));
        };
        let named = |name: &str| match self.texts.get(name) {
            Some(text) => Arg::Text(text.clone()),
            None => Arg::Value(Expr::Var(name.to_string(), line)),
        };
        let mut print = Print::braces(&format, args, named, line)?;
        if name == "println" {
            print.text(b"\n");
        }
        Ok(Stmt::Print(print))
    }
}

fn any_print(statements: &[Stmt], test: &mut dyn FnMut(&Print) -> bool) -> bool {
    statements.iter().any(|s| match s {
        Stmt::Print(p) => test(p),
        Stmt::If(_, a, b, _) => any_print(a, test) || any_print(b, test),
        Stmt::While(_, body, _) => any_print(body, test),
        Stmt::For(init, _, _, body, _) => {
            init.as_ref().is_some_and(|i| any_print(std::slice::from_ref(&**i), test)) || any_print(body, test)
        }
        _ => false,
    })
}

/// Does the program print anything?
pub(super) fn prints(unit: &Unit) -> bool {
    unit.funcs.iter().any(|f| any_print(&f.body, &mut |p| !p.items.is_empty()))
}

/// The `#include` lines a translated program needs.
pub(super) fn includes(unit: &Unit, cpp: bool) -> &'static str {
    let any = |first: bool| unit.funcs.iter().any(|f| any_print(&f.body, &mut |p| !p.items.is_empty() && p.first == first));
    match (cpp, any(true), any(false)) {
        (_, false, false) => "",
        (false, ..) => "#include <stdio.h>\n\n",
        (true, true, false) => "#include <cstdio>\n\n",
        (true, false, true) => "#include <iostream>\n\n",
        (true, true, true) => "#include <cstdio>\n#include <iostream>\n\n",
    }
}

/// Is there a call or an assignment in this expression? (Iterative.)
fn acts(expression: &Expr) -> (bool, bool) {
    let (mut calls, mut assigns) = (false, false);
    let mut work = vec![expression];
    while let Some(e) = work.pop() {
        match e {
            Expr::Num(..) | Expr::Var(..) => {}
            Expr::Index(_, e, _) | Expr::Unary(_, e, _) => work.push(e),
            Expr::Binary(_, a, b, _) => work.extend([&**a, &**b]),
            Expr::Assign(..) => assigns = true,
            Expr::Call(_, args, _) => {
                calls = true;
                work.extend(args);
            }
        }
    }
    (calls, assigns)
}

/// Does a function other than `main` print?
fn others_print(unit: &Unit) -> bool {
    unit.funcs.iter().any(|f| f.name != "main" && any_print(&f.body, &mut |p| !p.items.is_empty()))
}

/// Would another language work these values out in an order that shows?
pub(super) fn check_order(print: &Print, unit: &Unit, to_first: bool) -> Result<(), TranslateError> {
    let (mut calls, mut assigns) = (0, false);
    for value in print.values() {
        let (call, assign) = acts(value);
        calls += usize::from(call);
        assigns |= assign;
    }
    if calls > 0 && (calls > 1 || print.first != to_first) && others_print(unit) {
        return Err(err(
            print.line,
            "this prints the result of a function that prints as well, and the other language may do that in another order; put the result in a variable first",
        ));
    }
    if assigns && print.values().count() > 1 {
        return Err(err(print.line, "this changes a variable while printing several values; do that in a statement of its own first"));
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Between C and C++
// ---------------------------------------------------------------------------

/// The type of a value, when it is certain without the target's widths.
fn certain_type(e: &Expr, types: &HashMap<String, ScalarType>, returns: &HashMap<String, ScalarType>, cpp: bool) -> Option<ScalarType> {
    let of = |e: &Expr| certain_type(e, types, returns, cpp);
    let small = |t: ScalarType| match t {
        ScalarType::I32 | ScalarType::Bool => true,
        ScalarType::Int(IntTy { bits, .. }) => bits < 32,
        _ => false,
    };
    let truth = Some(if cpp { ScalarType::Bool } else { ScalarType::I32 });
    match e {
        Expr::Num(_, t, _) => Some(*t),
        Expr::Var(name, _) | Expr::Index(name, _, _) => types.get(name).copied(),
        Expr::Call(name, _, _) => returns.get(name).copied(),
        Expr::Unary("!", _, _) | Expr::Binary("&&" | "||" | "==" | "!=" | "<" | "<=" | ">" | ">=", _, _, _) => truth,
        Expr::Unary(op, inner, _) => match cast_target(op) {
            Some(t) => Some(t),
            None if matches!(*op, "-" | "~" | "+") && small(of(inner)?) => Some(ScalarType::I32),
            None => None,
        },
        Expr::Binary(_, a, b, _) => (small(of(a)?) && small(of(b)?)).then_some(ScalarType::I32),
        Expr::Assign(target, ..) => match &**target {
            LValue::Var(name, _) | LValue::Index(name, _, _) => types.get(name).copied(),
            LValue::Deref(..) => None,
        },
    }
}

fn element_types(statements: &[Stmt], types: &mut HashMap<String, ScalarType>) {
    for s in statements {
        match s {
            Stmt::DeclArray(name, _, _, source, _, _) => {
                types.insert(name.clone(), source.declared_type.unwrap_or(ScalarType::I32));
            }
            Stmt::If(_, a, b, _) => {
                element_types(a, types);
                element_types(b, types);
            }
            Stmt::While(_, body, _) => element_types(body, types),
            Stmt::For(init, _, _, body, _) => {
                if let Some(init) = init {
                    element_types(std::slice::from_ref(&**init), types);
                }
                element_types(body, types);
            }
            _ => {}
        }
    }
}

fn each_print(statements: &mut [Stmt], act: &mut dyn FnMut(&mut Print) -> Result<(), TranslateError>) -> Result<(), TranslateError> {
    for s in statements {
        match s {
            Stmt::Print(p) => act(p)?,
            Stmt::If(_, a, b, _) => {
                each_print(a, act)?;
                each_print(b, act)?;
            }
            Stmt::While(_, body, _) => each_print(body, act)?,
            Stmt::For(_, _, _, body, _) => each_print(body, act)?,
            _ => {}
        }
    }
    Ok(())
}

/// Turns the prints of a C program into C++ ones (`cpp`) or the other way
/// round. A C print with only plain numbers and text becomes `std::cout`;
/// the others stay a `printf`, which C++ has as well.
pub(super) fn settle(unit: &mut Unit, cpp: bool) -> Result<(), TranslateError> {
    let returns: HashMap<String, ScalarType> = unit.funcs.iter().map(|f| (f.name.clone(), f.return_type)).collect();
    let mut bodies: Vec<Vec<Stmt>> = unit.funcs.iter().map(|f| f.body.clone()).collect();
    for (f, body) in unit.funcs.iter().zip(&mut bodies) {
        let mut types: HashMap<String, ScalarType> = f.params.iter().cloned().zip(f.param_types.iter().copied()).collect();
        collect_cpp_binding_types(&f.body, &mut types, &returns);
        element_types(&f.body, &mut types);
        each_print(body, &mut |p| {
            let certain = |e: &Expr| certain_type(e, &types, &returns, !cpp);
            if cpp {
                let plain = p.items.iter().all(|item| match item {
                    Item::Text(_) => true,
                    Item::Value(e, Shown::Int) => certain(e) == Some(ScalarType::I32),
                    Item::Value(..) => false,
                });
                if p.first && plain && check_order(p, unit, false).is_ok() {
                    p.first = false;
                    for item in &mut p.items {
                        if let Item::Value(_, shown) = item {
                            *shown = Shown::Natural;
                        }
                    }
                }
                return Ok(());
            }
            if p.first {
                return Ok(());
            }
            check_order(p, unit, true)?;
            for item in &mut p.items {
                let Item::Value(e, shown) = item else { continue };
                *shown = match certain(e) {
                    Some(ScalarType::I32 | ScalarType::Bool) => Shown::Int,
                    Some(ScalarType::Int(IntTy { bits: 8, .. })) => Shown::Char,
                    Some(ScalarType::Int(IntTy { bits: 16, .. })) => Shown::Int,
                    Some(ScalarType::Int(IntTy { bits: 32, .. })) => Shown::Unsigned,
                    Some(ScalarType::Int(IntTy { signed: true, .. })) => Shown::Long("%ld"),
                    _ => return Err(err(p.line, "the type of a printed value is not certain, so it is unclear how printf should show it; put the value in an int first")),
                };
            }
            p.first = true;
            Ok(())
        })?;
    }
    for (f, body) in unit.funcs.iter_mut().zip(bodies) {
        f.body = body;
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// As source
// ---------------------------------------------------------------------------

/// One piece of a print, with its value already in the other language.
pub(super) enum Part {
    Text(Vec<u8>),
    Value(String, Shown),
    /// A Rust bool, which prints `true` or `false`.
    Word(String),
}

fn quoted(bytes: &[u8], c: bool) -> String {
    let mut out = String::from("\"");
    for (i, b) in bytes.iter().enumerate() {
        match b {
            b'\n' => out.push_str("\\n"),
            b'\t' => out.push_str("\\t"),
            b'\r' => out.push_str("\\r"),
            b'"' => out.push_str("\\\""),
            b'\\' => out.push_str("\\\\"),
            0x20..=0x7e => out.push(*b as char),
            _ => {
                let _ = write!(out, "\\x{b:02x}");
                // In C a hex digit after it would belong to the number.
                if c && bytes.get(i + 1).is_some_and(u8::is_ascii_hexdigit) {
                    out.push_str("\" \"");
                }
            }
        }
    }
    out.push('"');
    out
}

/// Without a pair of parentheses around the whole value.
fn bare(code: &str) -> &str {
    let Some(inner) = code.strip_prefix('(').and_then(|c| c.strip_suffix(')')) else { return code };
    let mut depth = 0i32;
    for c in inner.chars() {
        depth += i32::from(c == '(') - i32::from(c == ')');
        if depth < 0 {
            return code;
        }
    }
    inner
}

pub(super) fn printf_line(parts: &[Part]) -> String {
    let (mut format, mut values) = (Vec::new(), String::new());
    for part in parts {
        match part {
            Part::Text(text) => {
                for b in text {
                    format.push(*b);
                    if *b == b'%' {
                        format.push(b'%');
                    }
                }
            }
            Part::Value(code, shown) => {
                format.extend_from_slice(match shown {
                    Shown::Natural | Shown::Int => b"%d",
                    Shown::Unsigned => b"%u",
                    Shown::Hex => b"%x",
                    Shown::Char => b"%c",
                    Shown::Text => b"%s",
                    Shown::Long(place) => place.as_bytes(),
                });
                let _ = write!(values, ", {}", bare(code));
            }
            Part::Word(_) => {}
        }
    }
    format!("printf({}{values});", quoted(&format, true))
}

/// The `printf` that prints this fixed text.
pub(crate) fn printf_text(text: &[u8]) -> String {
    printf_line(&[Part::Text(text.to_vec())])
}

pub(super) fn cout_line(parts: &[Part]) -> String {
    let mut out = String::from("std::cout");
    for part in parts {
        match part {
            Part::Text(text) => {
                let _ = write!(out, " << {}", quoted(text, true));
            }
            Part::Value(code, _) | Part::Word(code) => {
                let simple = code.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') || bare(code) != code;
                let _ = if simple { write!(out, " << {code}") } else { write!(out, " << ({code})") };
            }
        }
    }
    out.push(';');
    out
}

/// The lines that print these parts in C or C++. A word becomes an `if`.
pub(super) fn c_lines(parts: Vec<Part>, cpp: bool) -> Vec<String> {
    let one = |parts: &[Part]| if cpp { cout_line(parts) } else { printf_line(parts) };
    let mut lines = Vec::new();
    let mut before = Vec::new();
    for part in parts {
        if let Part::Word(code) = &part {
            if !before.is_empty() {
                lines.push(one(&before));
                before.clear();
            }
            lines.push(format!("if ({}) {{", bare(code)));
            lines.push(format!("    {}", one(&[Part::Text(b"true".to_vec())])));
            lines.push("} else {".into());
            lines.push(format!("    {}", one(&[Part::Text(b"false".to_vec())])));
            lines.push("}".into());
        } else {
            before.push(part);
        }
    }
    if !before.is_empty() {
        lines.push(one(&before));
    }
    lines
}

pub(super) fn rust_line(parts: &[Part], line: usize) -> Result<String, TranslateError> {
    let (mut format, mut values) = (Vec::new(), String::new());
    for part in parts {
        match part {
            Part::Text(text) => {
                if let Some(b) = text.iter().find(|b| **b >= 0x80) {
                    return Err(err(line, format!("the character with number {b} cannot be printed the same way in Rust")));
                }
                for b in text {
                    format.push(*b);
                    if matches!(b, b'{' | b'}') {
                        format.push(*b);
                    }
                }
            }
            Part::Value(code, Shown::Natural | Shown::Int) | Part::Word(code) => {
                format.extend_from_slice(b"{}");
                let _ = write!(values, ", {}", bare(code));
            }
            Part::Value(_, shown) => {
                let place = match shown {
                    Shown::Char => "%c or putchar with a number that is not fixed",
                    Shown::Hex => "%x",
                    Shown::Unsigned => "%u",
                    _ => "this kind of value",
                };
                return Err(err(line, format!("unsupported: {place} has no counterpart in the Rust that is supported here")));
            }
        }
    }
    let whole = format.ends_with(b"\n");
    if whole {
        format.pop();
    }
    let name = if whole { "println" } else { "print" };
    Ok(match (format.is_empty(), values.is_empty()) {
        (true, true) if whole => "println!();".into(),
        _ => format!("{name}!({}{values});", quoted(&format, false)),
    })
}

/// How the `main` of a C or C++ program is written in Rust, whose own
/// `main` cannot give a number back.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum RustMain {
    /// Not `main`.
    No,
    /// All it can return is 0: `fn main()`.
    Plain,
    /// The answer comes from a function of its own, and `main` ends the
    /// program with it.
    Exit,
}

impl RustMain {
    pub(super) fn of(unit: &Unit, function: &Func) -> Self {
        fn only_zero(statements: &[Stmt]) -> bool {
            statements.iter().all(|s| match s {
                Stmt::Return(value, ..) => matches!(value, None | Some(Expr::Num(0, ..))),
                Stmt::If(_, a, b, _) => only_zero(a) && only_zero(b),
                Stmt::While(_, body, _) | Stmt::For(_, _, _, body, _) => only_zero(body),
                _ => true,
            })
        }
        if function.name != "main" {
            Self::No
        } else if only_zero(&function.body) && !unit.funcs.iter().any(|f| super::calls_function(&f.body, "main")) {
            Self::Plain
        } else {
            Self::Exit
        }
    }
}

/// The name of the function with the answer of `main`.
pub(super) fn answer_name(used: &std::collections::BTreeSet<String>) -> String {
    ["answer".to_string(), "main_answer".to_string()]
        .into_iter()
        .chain((1..).map(|n| format!("main_answer_{n}")))
        .find(|name| !used.contains(name))
        .expect("there is always another number")
}

/// The Rust `main` that ends the program with the result of `name`.
pub(super) fn exit_main(name: &str) -> String {
    format!("\nfn main() {{\n    std::process::exit({name}());\n}}\n")
}

// ---------------------------------------------------------------------------
// As assembly
// ---------------------------------------------------------------------------

/// `a7` for a Rust bool: not a print number, it prints one of two words.
const WORD: u64 = 0;

impl CodeGen {
    /// The type a value is turned into before it is printed, and `a7`.
    fn printed_as(&self, shown: Shown, t: ScalarType, line: usize) -> Result<(ScalarType, u64), TranslateError> {
        let ty = self.ty(t);
        let number = |bits, signed| Self::scalar(Ty { bits, signed });
        if t == ScalarType::Unit {
            return Err(err(line, "this function returns nothing, so there is nothing to print"));
        }
        if t.is_ptr() {
            let text = t.pointee().is_some_and(|t| self.ty(t).bits == 8);
            return match shown {
                Shown::Text | Shown::Natural if text => Ok((t, PRINT_TEXT)),
                Shown::Text => Err(err(line, "%s prints text, and this is not text: use a char array or a char pointer")),
                _ => Err(err(line, "this value is an address, and only text (%s) can be printed from an address; write * or [ ] to get the value there")),
            };
        }
        let wide = ty.bits == 64 && self.is_rv64();
        if wide && !matches!(shown, Shown::Natural | Shown::Long(_) | Shown::Text) {
            return Err(err(line, "this value is a long, and this place is for an int: use %ld"));
        }
        Ok(match shown {
            Shown::Int => (ScalarType::I32, PRINT_INT),
            Shown::Unsigned => (number(32, false), PRINT_UNSIGNED),
            Shown::Hex => (number(32, false), PRINT_HEX),
            Shown::Char => (number(8, false), PRINT_CHAR),
            Shown::Text => return Err(err(line, "%s prints text, and this value is a number: use %d")),
            Shown::Long(place) if !self.is_rv64() => {
                return Err(err(line, format!("unsupported: {place} needs a 64-bit program; use %d on RV32")))
            }
            Shown::Long(place) if !wide => return Err(err(line, format!("this value is an int, and {place} is for a long: use %d"))),
            Shown::Long(_) => (number(64, true), PRINT_INT),
            Shown::Natural => match t {
                ScalarType::Bool if self.source_language == "Rust" => (t, WORD),
                ScalarType::Bool => (t, PRINT_INT),
                // The small integers of Rust are numbers, and only its char is not.
                ScalarType::Byte => (ScalarType::I32, PRINT_INT),
                _ if self.source_language == "Rust" && ty.signed => (ScalarType::I32, PRINT_INT),
                _ if ty.bits == 8 => (number(8, false), PRINT_CHAR),
                _ if ty.bits >= 32 && !ty.signed => (t, PRINT_UNSIGNED),
                _ => (t, PRINT_INT),
            },
        })
    }

    fn print_call(&mut self, number: u64) {
        let what = match number {
            PRINT_TEXT => "print text",
            PRINT_CHAR => "print a character",
            PRINT_HEX => "print in hex",
            PRINT_UNSIGNED => "print an unsigned number",
            _ => "print a number",
        };
        self.line(&format!("li a7, {number}  # {what}"));
        self.line("ecall");
    }

    fn print_text(&mut self, text: &[u8]) {
        // Text ends at a zero byte, so a zero byte is printed on its own.
        // Longer text goes in pieces, because one print has a limit.
        for piece in text.split_inclusive(|b| *b == 0) {
            let (piece, zero) = piece.strip_suffix(&[0]).map_or((piece, false), |p| (p, true));
            for part in piece.chunks(crate::limits::MAX_PRINTED_TEXT_BYTES - 1) {
                if let [one] = part {
                    self.line(&format!("li a0, {one}"));
                    self.print_call(PRINT_CHAR);
                    continue;
                }
                let at = self.texts.iter().position(|t| t == part).unwrap_or_else(|| {
                    self.texts.push(part.to_vec());
                    self.texts.len() - 1
                });
                self.line(&format!("la a0, __text{}", at + 1));
                self.print_call(PRINT_TEXT);
            }
            if zero {
                self.line("li a0, 0");
                self.print_call(PRINT_CHAR);
            }
        }
    }

    fn print_value(&mut self, reg: &str, from: ScalarType, to: ScalarType, number: u64) {
        if number == WORD {
            let (no, end) = (self.label("print_false"), self.label("print_end"));
            self.line(&format!("beqz {reg}, {no}"));
            self.print_text(b"true");
            self.line(&format!("j {end}"));
            let _ = writeln!(self.out, "{no}:");
            self.print_text(b"false");
            let _ = writeln!(self.out, "{end}:");
            return;
        }
        if number != PRINT_TEXT {
            self.convert(reg, from, to);
        }
        self.line(&format!("mv a0, {reg}"));
        self.print_call(number);
    }

    #[inline(never)]
    pub(super) fn emit_print(&mut self, print: &Print, ctx: &mut FnCtx) -> Result<(), TranslateError> {
        let mut ways = Vec::new();
        for item in &print.items {
            if let Item::Value(e, shown) = item {
                let t = self.expr_type(e, ctx);
                let (to, number) = self.printed_as(*shown, t, print.line)?;
                ways.push((t, to, number));
            }
        }
        let mut ways = ways.into_iter();
        // A value that calls a function or changes a variable is worked out
        // before the first thing is printed, as in the source language.
        let ahead = print.first && print.values().any(|e| acts(e) != (false, false));
        let base = ctx.depth;
        if ahead {
            if print.values().count() >= TEMPS.len() {
                return Err(err(print.line, "too many values in one print when one of them calls a function; use two prints"));
            }
            for e in print.values() {
                self.emit_expr(e, ctx)?;
            }
        }
        let mut held = base;
        for item in &print.items {
            match item {
                Item::Text(text) => self.print_text(text),
                Item::Value(e, _) => {
                    let Some((from, to, number)) = ways.next() else { continue };
                    let reg = if ahead {
                        held += 1;
                        TEMPS[held - 1]
                    } else {
                        let reg = self.emit_expr(e, ctx)?;
                        ctx.depth = base;
                        reg
                    };
                    if ahead && self.is_rv64() && self.ty(from).bits == 32 && !self.ty(from).signed {
                        // A call in a later value may have saved and
                        // reloaded this one as a signed 32-bit number.
                        self.normalize(reg, from);
                    }
                    self.print_value(reg, from, to, number);
                }
            }
        }
        ctx.depth = base;
        Ok(())
    }

    /// The fixed text of the prints, after the program's own data.
    pub(super) fn emit_texts(&mut self) {
        let texts = std::mem::take(&mut self.texts);
        if texts.is_empty() {
            return;
        }
        self.line("");
        self.line(".section .rodata");
        for (i, text) in texts.iter().enumerate() {
            let _ = writeln!(self.out, "__text{}:", i + 1);
            if text.iter().all(|b| matches!(b, b'\n' | b'\t' | b'\r' | 0x20..=0x7e)) {
                let _ = writeln!(self.out, "    .string {}", quoted(text, false));
            } else {
                let bytes: Vec<String> = text.iter().chain(&[0]).map(u8::to_string).collect();
                for row in bytes.chunks(16) {
                    let _ = writeln!(self.out, "    .byte {}", row.join(", "));
                }
            }
        }
    }
}
