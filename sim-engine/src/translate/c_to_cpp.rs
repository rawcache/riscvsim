//! C to C++ for programs with pointers, strings, globals, structs, unions,
//! enums and typedefs.
//!
//! C++ takes most of this C as it is, so the text of the program stays: this
//! reads it once more with the types in view and notes the few places where
//! the languages part. Those get a cast, another name, a declaration, or an
//! error that says why the program has no C++ that is sure to be the same.
//!
//! The C compiler has accepted the program before this runs, so what is
//! wrong as C needs no words here.

use super::identifiers::{identifier_map, IdentifierTarget};
use super::{preprocess, TranslateError};
use std::collections::{BTreeMap, BTreeSet};

type Outcome<T> = Result<T, TranslateError>;

fn err(line: usize, message: impl Into<String>) -> TranslateError {
    TranslateError::new(line, message)
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    Id,
    Num,
    Str,
    Chr,
    Punct,
    End,
}

#[derive(Clone, Copy, Debug)]
struct Token {
    kind: Kind,
    start: usize,
    end: usize,
    line: usize,
}

/// The types of C, as far as C++ tells them apart.
#[derive(Clone, PartialEq, Eq, Debug)]
enum Ty {
    Void,
    Bool,
    Char,
    SignedChar,
    UnsignedChar,
    Short,
    UnsignedShort,
    Int,
    Unsigned,
    Long,
    UnsignedLong,
    LongLong,
    UnsignedLongLong,
    /// The `const char` of a string literal.
    Letter,
    Record(usize),
    Enum(usize),
    Pointer(Box<Ty>),
    Array(Box<Ty>, usize),
}

impl Ty {
    fn pointer(self) -> Ty {
        Ty::Pointer(Box::new(self))
    }

    /// An array stands for the address of its first element.
    fn decayed(&self) -> Ty {
        match self {
            Ty::Array(element, _) => (**element).clone().pointer(),
            other => other.clone(),
        }
    }

    /// The numbers it holds, `long` once as wide as it can be and once as
    /// narrow.
    fn limits(&self, wide: bool) -> Option<(i128, i128)> {
        let (bits, signed) = match self {
            Ty::Bool => return Some((0, 1)),
            Ty::Char | Ty::Letter | Ty::UnsignedChar => (8, false),
            Ty::SignedChar => (8, true),
            Ty::Short => (16, true),
            Ty::UnsignedShort => (16, false),
            Ty::Int | Ty::Enum(_) => (32, true),
            Ty::Unsigned => (32, false),
            Ty::Long => (if wide { 64 } else { 32 }, true),
            Ty::UnsignedLong => (if wide { 64 } else { 32 }, false),
            Ty::LongLong => (64, true),
            Ty::UnsignedLongLong => (64, false),
            _ => return None,
        };
        Some(if signed { (-(1 << (bits - 1)), (1 << (bits - 1)) - 1) } else { (0, (1 << bits) - 1) })
    }

    /// The type C calculates in.
    fn promoted(&self) -> Ty {
        match self {
            Ty::Unsigned | Ty::Long | Ty::UnsignedLong | Ty::LongLong | Ty::UnsignedLongLong => self.clone(),
            Ty::Array(..) | Ty::Pointer(_) | Ty::Record(_) | Ty::Void => self.decayed(),
            _ => Ty::Int,
        }
    }
}

struct Record {
    union: bool,
    /// What C++ calls it, with the record around it: `Outer::Inner`.
    name: Option<String>,
    /// Is `struct` or `union` part of the name?
    tagged: bool,
    outer: Option<usize>,
    members: Vec<(String, Ty)>,
    /// Where its `}` is.
    defined: Option<usize>,
}

struct Enumeration {
    name: Option<String>,
    tagged: bool,
    outer: Option<usize>,
    /// Where its `{` is.
    open: usize,
    /// It gets any int, so its size must be that of an int.
    any: bool,
}

#[derive(Clone)]
enum Symbol {
    Typedef(Ty),
    Variable(Ty),
    /// A variable of an earlier `case`, which has braces of its own in C++.
    Closed,
    Function,
    Constant(i128, usize),
}

#[derive(Clone, Copy, PartialEq)]
enum Tag {
    Record(usize),
    Enum(usize),
}

#[derive(Default)]
struct Scope {
    names: BTreeMap<String, Symbol>,
    tags: BTreeMap<String, Tag>,
}

#[derive(Clone)]
struct Function {
    result: Ty,
    parameters: Vec<Ty>,
    names: Vec<String>,
    /// Is there a body somewhere?
    defined: bool,
}

/// Where a change goes when several meet at one place.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Order {
    /// After what ends here.
    After,
    /// Before what starts here; the last one noted is the outermost.
    Before,
    Instead,
}

#[derive(Clone)]
struct Change {
    start: usize,
    end: usize,
    order: Order,
    text: String,
}

/// An expression that was read.
#[derive(Clone)]
struct Value {
    start: usize,
    end: usize,
    ty: Ty,
    /// Its number, when the program fixes it.
    number: Option<i128>,
    /// `0` as written: also the pointer to nothing.
    zero: bool,
    /// A name, a call and the like: nothing binds tighter.
    tight: bool,
    /// Working it out changes nothing.
    pure: bool,
    /// The entries of `reads` this expression made.
    members: Vec<usize>,
    /// `x++` on an enum, whose old value C++ does not get.
    old: bool,
}

#[derive(Clone, Copy, PartialEq)]
enum Use {
    Read,
    Write,
    Both,
}

struct MemberUse {
    union: usize,
    member: usize,
    how: Use,
    line: usize,
}

#[derive(Default)]
struct Switch {
    unsigned: bool,
    /// Where the statements after the last label begin.
    segment: Option<usize>,
    /// The variables with a first value since then.
    declared: Vec<String>,
    depth: usize,
    default: bool,
}

struct Translator<'a> {
    source: &'a str,
    tokens: Vec<Token>,
    at: usize,
    renamed: BTreeMap<String, String>,
    changes: Vec<Change>,
    records: Vec<Record>,
    enums: Vec<Enumeration>,
    /// The type that starts at a token, the same each time it is read.
    known: BTreeMap<usize, Tag>,
    scopes: Vec<Scope>,
    inside: Vec<usize>,
    functions: BTreeMap<String, Function>,
    declared: BTreeSet<String>,
    globals: BTreeSet<String>,
    /// Only the outside of functions is read.
    outline: bool,
    result: Ty,
    function_start: usize,
    uses: Vec<MemberUse>,
    /// Old values of enums in the expression at hand.
    old_values: usize,
    /// The start of an expression whose value nobody looks at.
    unused: Option<usize>,
    switches: Vec<Switch>,
    breaks: Vec<bool>,
    last_names: BTreeSet<String>,
    /// The declarations the function at hand needs in front of it.
    missing: Vec<String>,
}

const PRINTERS: [&str; 3] = ["printf", "puts", "putchar"];
/// Words of C this reads itself.
const WORDS: [&str; 30] = [
    "int", "char", "short", "long", "signed", "unsigned", "void", "bool", "_Bool", "struct", "union", "enum", "typedef", "if", "else", "while",
    "for", "do", "switch", "case", "default", "return", "break", "continue", "sizeof", "true", "false", "NULL", "const", "extern",
];
/// Names the C++ headers use for functions and types of their own.
const LIBRARY: [&str; 27] = [
    "std", "remove", "rename", "abs", "labs", "atoi", "malloc", "free", "calloc", "realloc", "exit", "abort", "rand", "srand", "strlen", "strcpy",
    "strcat", "strcmp", "strchr", "strstr", "memcpy", "memset", "memcmp", "memmove", "getchar", "gets", "div",
];
const HEADER_TYPES: [(&str, Ty); 9] = [
    ("size_t", Ty::UnsignedLong),
    ("int8_t", Ty::SignedChar),
    ("uint8_t", Ty::UnsignedChar),
    ("int16_t", Ty::Short),
    ("uint16_t", Ty::UnsignedShort),
    ("int32_t", Ty::Int),
    ("uint32_t", Ty::Unsigned),
    ("int64_t", Ty::LongLong),
    ("uint64_t", Ty::UnsignedLongLong),
];

pub(super) fn translate(source: &str) -> Outcome<String> {
    // Includes alone can be handled here, and then comments stay.
    let directives: Vec<&str> = source.lines().map(str::trim_start).filter(|l| l.starts_with('#')).collect();
    let direct = !source.contains("\\\n") && directives.iter().all(|l| l[1..].trim_start().starts_with("include"));
    let expanded;
    let text = if direct || !preprocess::needed(source) {
        source
    } else {
        expanded = tidy(&preprocess::preprocess(source, false)?.0);
        expanded.trim_end()
    };
    let mut changes = Vec::new();
    let tokens = tokens(text, &mut changes);
    let word = |t: &Token| &text[t.start..t.end];
    let own = |name: &str| {
        // Followed by `(` and then, after the `)`, by `{`: defined here.
        tokens.iter().enumerate().any(|(i, t)| {
            t.kind == Kind::Id && word(t) == name && tokens.get(i + 1).is_some_and(|n| word(n) == "(") && {
                let close = closing(text, &tokens, i + 1);
                tokens.get(close + 1).is_some_and(|n| word(n) == "{")
            }
        })
    };
    let header_words: Vec<&str> = HEADER_TYPES.iter().map(|t| t.0).chain(["EXIT_SUCCESS", "EXIT_FAILURE", "INT32_MAX", "INT32_MIN", "UINT32_MAX"]).collect();
    let names: Vec<&str> = tokens
        .iter()
        .filter(|t| t.kind == Kind::Id)
        .map(word)
        .filter(|w| !WORDS.contains(w) && !(PRINTERS.contains(w) && !own(w)) && !(direct && !directives.is_empty() && header_words.contains(w)))
        .collect();
    let mut renamed = identifier_map(names.iter().copied(), IdentifierTarget::Cpp);
    let taken: BTreeSet<String> = renamed.values().cloned().collect();
    for name in names {
        if LIBRARY.contains(&name) || PRINTERS.contains(&name) {
            let mut other = format!("riscvsim_{name}");
            while taken.contains(&other) {
                other.push('_');
            }
            renamed.insert(name.to_string(), other);
        }
    }
    for t in tokens.iter().filter(|t| t.kind == Kind::Id) {
        if let Some(other) = renamed.get(word(t)).filter(|other| *other != word(t)) {
            changes.push(Change { start: t.start, end: t.end, order: Order::Instead, text: other.clone() });
        }
    }
    let kept = changes.clone();
    let mut translator = Translator {
        source: text,
        tokens,
        at: 0,
        renamed,
        changes,
        records: Vec::new(),
        enums: Vec::new(),
        known: BTreeMap::new(),
        scopes: Vec::new(),
        inside: Vec::new(),
        functions: BTreeMap::new(),
        declared: BTreeSet::new(),
        globals: BTreeSet::new(),
        outline: true,
        result: Ty::Void,
        function_start: 0,
        uses: Vec::new(),
        old_values: 0,
        unused: None,
        switches: Vec::new(),
        breaks: Vec::new(),
        last_names: BTreeSet::new(),
        missing: Vec::new(),
    };
    translator.unit()?;
    translator.outline = false;
    translator.changes = kept;
    translator.uses.clear();
    translator.unit()?;
    translator.unions()?;
    translator.enum_sizes();
    let body = translator.rendered(0, text.len());
    let mut out = String::from("// Generated by the studyriscv C-to-C++ translator.\n");
    if translator.tokens.iter().any(|t| translator.word(*t) == "char") {
        out.push_str("// A char goes from 0 to 255, as on RISC-V. Elsewhere, compile with -funsigned-char.\n");
    }
    out.push('\n');
    let mut headers = BTreeSet::new();
    if translator.tokens.iter().any(|t| t.kind == Kind::Id && PRINTERS.contains(&translator.word(*t)) && !translator.functions.contains_key(translator.word(*t))) {
        headers.insert("cstdio".to_string());
    }
    if direct {
        for line in &directives {
            let name = line.split(['<', '"', '>']).nth(1).unwrap_or("").trim_end_matches(".h");
            if matches!(name, "stdint" | "stdlib" | "string") {
                headers.insert(format!("c{name}"));
            } else if name == "stdio" {
                headers.insert("cstdio".into());
            }
        }
    }
    for header in &headers {
        out.push_str(&format!("#include <{header}>\n"));
    }
    if !headers.is_empty() {
        out.push('\n');
    }
    out.push_str(body.trim_start_matches('\n'));
    if !out.ends_with('\n') {
        out.push('\n');
    }
    Ok(out)
}

/// Macros leave blanks around what they stand for.
fn tidy(source: &str) -> String {
    let mut out = String::with_capacity(source.len());
    for line in source.lines() {
        let body = line.trim_start();
        out.push_str(&line[..line.len() - body.len()]);
        let (mut quote, mut escaped, mut blank) = (None, false, false);
        for c in body.trim_end().chars() {
            if let Some(q) = quote {
                out.push(c);
                if !escaped && c == q {
                    quote = None;
                }
                escaped = c == '\\' && !escaped;
                continue;
            }
            if c == ' ' {
                blank = true;
                continue;
            }
            if std::mem::take(&mut blank) && !matches!(c, ')' | ']' | ';' | ',') && !out.ends_with(['(', '[']) {
                out.push(' ');
            }
            out.push(c);
            if matches!(c, '"' | '\'') {
                (quote, escaped) = (Some(c), false);
            }
        }
        out.push('\n');
    }
    out
}

/// The position of the bracket that ends the one at `open`.
fn closing(source: &str, tokens: &[Token], open: usize) -> usize {
    let mut depth = 0usize;
    for (i, t) in tokens.iter().enumerate().skip(open) {
        if t.kind == Kind::Punct {
            match &source[t.start..t.end] {
                "(" | "[" | "{" => depth += 1,
                ")" | "]" | "}" => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        return i;
                    }
                }
                _ => {}
            }
        }
    }
    tokens.len() - 1
}

fn tokens(source: &str, changes: &mut Vec<Change>) -> Vec<Token> {
    let bytes = source.as_bytes();
    let (mut at, mut line, mut list) = (0, 1, Vec::new());
    while at < bytes.len() {
        let start = at;
        let c = bytes[at];
        let kind = match c {
            b'\n' => {
                line += 1;
                at += 1;
                continue;
            }
            _ if c.is_ascii_whitespace() => {
                at += 1;
                continue;
            }
            b'#' => {
                while at < bytes.len() && bytes[at] != b'\n' {
                    at += 1;
                }
                let end = (at + 1).min(bytes.len());
                changes.push(Change { start, end, order: Order::Instead, text: String::new() });
                continue;
            }
            b'/' if bytes.get(at + 1) == Some(&b'/') => {
                while at < bytes.len() && bytes[at] != b'\n' {
                    at += 1;
                }
                continue;
            }
            b'/' if bytes.get(at + 1) == Some(&b'*') => {
                at += 2;
                while at < bytes.len() && !bytes[at..].starts_with(b"*/") {
                    line += usize::from(bytes[at] == b'\n');
                    at += 1;
                }
                at = (at + 2).min(bytes.len());
                continue;
            }
            b'"' | b'\'' => {
                at += 1;
                while at < bytes.len() && bytes[at] != c {
                    at += 1 + usize::from(bytes[at] == b'\\');
                }
                at = (at + 1).min(bytes.len());
                if c == b'"' { Kind::Str } else { Kind::Chr }
            }
            _ if c.is_ascii_alphabetic() || c == b'_' => {
                while at < bytes.len() && (bytes[at].is_ascii_alphanumeric() || bytes[at] == b'_') {
                    at += 1;
                }
                Kind::Id
            }
            _ if c.is_ascii_digit() => {
                while at < bytes.len() && (bytes[at].is_ascii_alphanumeric() || bytes[at] == b'_') {
                    at += 1;
                }
                Kind::Num
            }
            _ => {
                const LONG: [&str; 22] = [
                    "...", "<<=", ">>=", "->", "++", "--", "<<", ">>", "<=", ">=", "==", "!=", "&&", "||", "+=", "-=", "*=", "/=", "%=", "&=", "|=", "^=",
                ];
                at += LONG.iter().find(|p| bytes[at..].starts_with(p.as_bytes())).map_or(1, |p| p.len());
                while !source.is_char_boundary(at) {
                    at += 1;
                }
                Kind::Punct
            }
        };
        list.push(Token { kind, start, end: at, line });
    }
    list.push(Token { kind: Kind::End, start: source.len(), end: source.len(), line });
    list
}

/// The bytes of a string or character literal.
fn literal(text: &str) -> Vec<u32> {
    let inner = &text.as_bytes()[1..text.len().max(2) - 1];
    let (mut at, mut out) = (0, Vec::new());
    while at < inner.len() {
        if inner[at] != b'\\' {
            out.push(inner[at].into());
            at += 1;
            continue;
        }
        at += 1;
        let c = inner.get(at).copied().unwrap_or(b'\\');
        at += 1;
        let digits = |at: &mut usize, radix: u32, most: usize| {
            let mut n = 0u32;
            for _ in 0..most {
                let Some(d) = inner.get(*at).and_then(|b| (*b as char).to_digit(radix)) else { break };
                n = n.wrapping_mul(radix).wrapping_add(d);
                *at += 1;
            }
            n & 255
        };
        out.push(match c {
            b'n' => 10,
            b't' => 9,
            b'r' => 13,
            b'a' => 7,
            b'b' => 8,
            b'f' => 12,
            b'v' => 11,
            b'x' => digits(&mut at, 16, usize::MAX),
            b'0'..=b'7' => {
                at -= 1;
                digits(&mut at, 8, 3)
            }
            other => other.into(),
        });
    }
    out
}

impl Translator<'_> {
    // -- reading ---------------------------------------------------------

    fn word(&self, token: Token) -> &str {
        &self.source[token.start..token.end]
    }

    fn peek(&self) -> Token {
        self.tokens[self.at]
    }

    fn is(&self, text: &str) -> bool {
        self.ahead(0, text)
    }

    fn ahead(&self, by: usize, text: &str) -> bool {
        let t = self.tokens[(self.at + by).min(self.tokens.len() - 1)];
        matches!(t.kind, Kind::Id | Kind::Punct) && self.word(t) == text
    }

    fn next(&mut self) -> Token {
        let t = self.peek();
        if self.at + 1 < self.tokens.len() {
            self.at += 1;
        }
        t
    }

    fn eat(&mut self, text: &str) -> bool {
        let found = self.is(text);
        if found {
            self.next();
        }
        found
    }

    fn expect(&mut self, text: &str) -> Outcome<Token> {
        if self.is(text) {
            return Ok(self.next());
        }
        let t = self.peek();
        Err(err(t.line, format!("unsupported: this cannot be translated from C to C++ yet: expected '{text}' before '{}'", self.word(t))))
    }

    fn line(&self) -> usize {
        self.peek().line
    }

    /// Where the last token ended.
    fn end(&self) -> usize {
        self.tokens[self.at.saturating_sub(1)].end
    }

    // -- changing --------------------------------------------------------

    fn change(&mut self, start: usize, end: usize, order: Order, text: impl Into<String>) {
        self.changes.push(Change { start, end, order, text: text.into() });
    }

    fn before(&mut self, at: usize, text: impl Into<String>) {
        self.change(at, at, Order::Before, text);
    }

    fn after(&mut self, at: usize, text: impl Into<String>) {
        self.change(at, at, Order::After, text);
    }

    /// The source between two places with the changes in it.
    fn rendered(&self, start: usize, end: usize) -> String {
        let mut here: Vec<(usize, &Change)> = self
            .changes
            .iter()
            .enumerate()
            .filter(|(_, c)| {
                c.start >= start
                    && c.end <= end
                    && !(c.start == c.end && (c.order == Order::After && c.start == start || c.order == Order::Before && c.start == end) && start != end && start != 0)
            })
            .collect();
        here.sort_by_key(|(i, c)| (c.start, c.order, if c.order == Order::Before { usize::MAX - i } else { *i }));
        let (mut out, mut at) = (String::new(), start);
        for (_, change) in here {
            // Something around it was replaced as a whole.
            if change.start < at {
                continue;
            }
            out.push_str(&self.source[at..change.start]);
            out.push_str(&change.text);
            at = change.end;
        }
        out.push_str(&self.source[at..end]);
        out
    }

    /// Replace a stretch and everything noted inside it.
    fn replace(&mut self, start: usize, end: usize, text: String) {
        self.changes.retain(|c| c.start < start || c.end > end || c.start == end && c.end == end && c.order != Order::After);
        self.change(start, end, Order::Instead, text);
    }

    // -- names -----------------------------------------------------------

    fn name_of(&self, name: &str) -> String {
        self.renamed.get(name).cloned().unwrap_or_else(|| name.to_string())
    }

    fn find(&self, name: &str) -> Option<Symbol> {
        self.scopes.iter().rev().find_map(|s| s.names.get(name)).cloned()
    }

    fn find_tag(&self, tag: &str) -> Option<Tag> {
        self.scopes.iter().rev().find_map(|s| s.tags.get(tag)).copied()
    }

    fn declare(&mut self, name: String, symbol: Symbol) {
        if let Some(scope) = self.scopes.last_mut() {
            scope.names.insert(name, symbol);
        }
    }

    /// `Outer::` for something declared inside a struct and used outside it.
    fn prefix(&self, outer: Option<usize>, line: usize) -> Outcome<String> {
        match outer {
            Some(id) if !self.inside.contains(&id) => match &self.records[id].name {
                Some(name) => Ok(format!("{name}::")),
                None => Err(err(
                    line,
                    "unsupported: this uses a type from inside a struct without a name; in C++ it belongs to that struct, so move it out in front of it",
                )),
            },
            _ => Ok(String::new()),
        }
    }

    /// How the type is written in a cast.
    fn type_text(&self, ty: &Ty, line: usize) -> Outcome<String> {
        let nameless = |what: &str| err(line, format!("unsupported: C++ needs a cast to {what} here, and it has no name; give it one"));
        Ok(match ty {
            Ty::Void => "void".into(),
            Ty::Bool => "bool".into(),
            Ty::Char => "char".into(),
            Ty::Letter => "const char".into(),
            Ty::SignedChar => "signed char".into(),
            Ty::UnsignedChar => "unsigned char".into(),
            Ty::Short => "short".into(),
            Ty::UnsignedShort => "unsigned short".into(),
            Ty::Int => "int".into(),
            Ty::Unsigned => "unsigned int".into(),
            Ty::Long => "long".into(),
            Ty::UnsignedLong => "unsigned long".into(),
            Ty::LongLong => "long long".into(),
            Ty::UnsignedLongLong => "unsigned long long".into(),
            Ty::Record(id) => {
                let record = &self.records[*id];
                let name = record.name.as_ref().ok_or_else(|| nameless("this struct"))?;
                match (record.tagged, record.union) {
                    (false, _) => name.clone(),
                    (true, true) => format!("union {name}"),
                    (true, false) => format!("struct {name}"),
                }
            }
            Ty::Enum(id) => {
                let e = &self.enums[*id];
                let name = e.name.as_ref().ok_or_else(|| nameless("this enum"))?;
                if e.tagged { format!("enum {name}") } else { name.clone() }
            }
            Ty::Pointer(inner) => {
                let inner = self.type_text(inner, line)?;
                if inner.ends_with('*') { format!("{inner}*") } else { format!("{inner} *") }
            }
            Ty::Array(..) => return Err(nameless("this array")),
        })
    }

    // -- conversions -----------------------------------------------------

    fn cast(&mut self, value: &Value, ty: &Ty) -> Outcome<()> {
        let line = self.line();
        let text = self.type_text(ty, line)?;
        if let Ty::Enum(id) = ty {
            self.enums[*id].any = true;
        }
        if value.tight {
            self.before(value.start, format!("({text})"));
        } else {
            self.before(value.start, format!("({text})("));
            self.after(value.end, ")");
        }
        Ok(())
    }

    /// `value` goes where a `ty` belongs; `list` when that is between
    /// braces, where C++ takes no number that might not fit.
    fn convert(&mut self, value: &Value, ty: &Ty, list: bool) -> Outcome<()> {
        let from = value.ty.decayed();
        let cast = match (ty, &from) {
            (Ty::Pointer(to), Ty::Pointer(from)) => to != from && !(**to == Ty::Void && **from != Ty::Letter),
            (Ty::Pointer(_), _) => !value.zero,
            (Ty::Enum(a), Ty::Enum(b)) => a != b,
            (Ty::Enum(_), _) => true,
            (Ty::Bool, Ty::Pointer(_)) => false,
            _ if list => match (value.number, ty.limits(false), from.limits(true)) {
                (Some(n), Some((low, high)), _) => n < low || n > high,
                (None, Some((low, high)), Some((from, to))) => from < low || to > high,
                _ => false,
            },
            _ => false,
        };
        if cast { self.cast(value, ty) } else { Ok(()) }
    }

    // -- declarations ----------------------------------------------------

    fn unit(&mut self) -> Outcome<()> {
        self.at = 0;
        self.scopes = vec![Scope::default()];
        self.declared.clear();
        self.globals.clear();
        for (name, ty) in HEADER_TYPES {
            self.declare(name.into(), Symbol::Typedef(ty));
        }
        while self.peek().kind != Kind::End {
            self.external()?;
        }
        Ok(())
    }

    fn type_ahead(&self, by: usize) -> bool {
        let t = self.tokens[(self.at + by).min(self.tokens.len() - 1)];
        if t.kind != Kind::Id {
            return false;
        }
        let word = self.word(t);
        match self.find(word) {
            Some(Symbol::Typedef(_)) => true,
            Some(_) => false,
            None => WORDS[..13].contains(&word) || matches!(word, "const" | "extern"),
        }
    }

    /// The words before the first name of a declaration.
    #[inline(never)]
    fn specifiers(&mut self) -> Outcome<(Ty, bool)> {
        let (mut typedef, mut found) = (false, None);
        let mut words: Vec<String> = Vec::new();
        while self.type_ahead(0) {
            let t = self.peek();
            let word = self.word(t).to_string();
            match word.as_str() {
                "typedef" => typedef = true,
                "const" | "extern" => {}
                "struct" | "union" | "enum" => {
                    found = Some(self.tag(word == "enum", word == "union")?);
                    continue;
                }
                "_Bool" => {
                    self.change(t.start, t.end, Order::Instead, "bool");
                    words.push("bool".into());
                }
                "void" | "bool" | "int" | "char" | "short" | "long" | "signed" | "unsigned" => words.push(word),
                _ if found.is_some() || !words.is_empty() => break,
                _ => {
                    if let Some(Symbol::Typedef(ty)) = self.find(&word) {
                        found = Some(ty);
                    }
                }
            }
            self.next();
        }
        if let Some(ty) = found {
            return Ok((ty, typedef));
        }
        let has = |w: &str| words.iter().any(|x| x == w);
        let unsigned = has("unsigned");
        Ok((
            match words.iter().filter(|w| *w == "long").count() {
                _ if has("void") => Ty::Void,
                _ if has("bool") => Ty::Bool,
                _ if has("char") => match (unsigned, has("signed")) {
                    (true, _) => Ty::UnsignedChar,
                    (_, true) => Ty::SignedChar,
                    _ => Ty::Char,
                },
                _ if has("short") => if unsigned { Ty::UnsignedShort } else { Ty::Short },
                0 => if unsigned { Ty::Unsigned } else { Ty::Int },
                1 => if unsigned { Ty::UnsignedLong } else { Ty::Long },
                _ => if unsigned { Ty::UnsignedLongLong } else { Ty::LongLong },
            },
            typedef,
        ))
    }

    /// `struct S`, `union U { ... }`, `enum E { ... }`.
    #[inline(never)]
    fn tag(&mut self, is_enum: bool, union: bool) -> Outcome<Ty> {
        let first = self.next();
        let name = (self.peek().kind == Kind::Id).then(|| self.next());
        let opens = self.is("{");
        let tag = name.map(|t| self.word(t).to_string());
        // `struct S { ... }` and `struct S;` mean a new one in this scope.
        let new = opens || self.is(";");
        let old = tag.as_ref().and_then(|t| if new { self.scopes.last().and_then(|s| s.tags.get(t)).copied() } else { self.find_tag(t) });
        let outer = self.inside.last().copied();
        let id = match old.or_else(|| self.known.get(&first.start).copied()) {
            Some(id) => id,
            None => {
                let id = if is_enum {
                    self.enums.push(Enumeration { name: None, tagged: tag.is_some(), outer, open: 0, any: false });
                    Tag::Enum(self.enums.len() - 1)
                } else {
                    self.records.push(Record { union, name: None, tagged: tag.is_some(), outer, members: Vec::new(), defined: None });
                    Tag::Record(self.records.len() - 1)
                };
                self.known.insert(first.start, id);
                id
            }
        };
        if let (None, Some(tag)) = (old, &tag) {
            // The name of the outer one is known here: it was read first.
            let around = outer.and_then(|o| self.records[o].name.clone()).map(|o| o + "::").unwrap_or_default();
            let full = Some(around + &self.name_of(tag));
            match id {
                Tag::Record(id) if self.records[id].name.is_none() => self.records[id].name = full,
                Tag::Enum(id) if self.enums[id].name.is_none() => self.enums[id].name = full,
                _ => {}
            }
            if let Some(scope) = self.scopes.last_mut() {
                scope.tags.insert(tag.clone(), id);
            }
        }
        if let (false, Some(name)) = (opens, name) {
            let outer = match id {
                Tag::Record(id) => self.records[id].outer,
                Tag::Enum(id) => self.enums[id].outer,
            };
            let prefix = self.prefix(outer, name.line)?;
            if !prefix.is_empty() {
                self.before(name.start, prefix);
            }
        }
        match id {
            Tag::Record(id) => {
                if opens {
                    self.members(id)?;
                }
                Ok(Ty::Record(id))
            }
            Tag::Enum(id) => {
                if opens {
                    self.enumerators(id)?;
                }
                Ok(Ty::Enum(id))
            }
        }
    }

    #[inline(never)]
    fn members(&mut self, id: usize) -> Outcome<()> {
        self.expect("{")?;
        self.inside.push(id);
        let mut members = Vec::new();
        while !self.is("}") && self.peek().kind != Kind::End {
            let (base, _) = self.specifiers()?;
            loop {
                let (name, ty) = self.declarator(base.clone())?;
                if let Some(name) = name {
                    members.push((self.word(name).to_string(), ty));
                }
                if !self.eat(",") {
                    break;
                }
            }
            self.expect(";")?;
        }
        self.inside.pop();
        let close = self.expect("}")?;
        self.records[id].members = members;
        self.records[id].defined = Some(close.start);
        Ok(())
    }

    #[inline(never)]
    fn enumerators(&mut self, id: usize) -> Outcome<()> {
        self.enums[id].open = self.expect("{")?.start;
        let mut next = 0;
        while self.peek().kind == Kind::Id {
            let name = self.next();
            if self.eat("=") {
                next = self.assignment()?.number.unwrap_or(0);
            }
            let name = self.word(name).to_string();
            self.declare(name, Symbol::Constant(next, id));
            next += 1;
            if !self.eat(",") {
                break;
            }
        }
        self.expect("}")?;
        Ok(())
    }

    /// `*name[3]`, with or without the name.
    #[inline(never)]
    fn declarator(&mut self, mut ty: Ty) -> Outcome<(Option<Token>, Ty)> {
        while self.is("*") || self.is("const") {
            if self.next().kind == Kind::Punct {
                ty = ty.pointer();
            }
        }
        let name = (self.peek().kind == Kind::Id).then(|| self.next());
        let mut sizes = Vec::new();
        while self.eat("[") {
            sizes.push(if self.is("]") { usize::MAX } else { self.assignment()?.number.unwrap_or(0) as usize });
            self.expect("]")?;
        }
        for size in sizes.into_iter().rev() {
            ty = Ty::Array(Box::new(ty), size);
        }
        Ok((name, ty))
    }

    /// Everything outside of functions.
    #[inline(never)]
    fn external(&mut self) -> Outcome<()> {
        if self.eat(";") {
            return Ok(());
        }
        let start = self.peek().start;
        self.function_start = start;
        if !self.type_ahead(0) {
            return Err(err(self.line(), "unsupported: C++ has no statements outside of functions; put them into int main() { ... }"));
        }
        let (base, typedef) = self.specifiers()?;
        if self.eat(";") {
            return Ok(());
        }
        let first = self.at;
        let (name, ty) = self.declarator(base.clone())?;
        if let Some(name) = name.filter(|_| self.is("(")) {
            return self.function(start, name, ty);
        }
        self.at = first;
        self.declarators(base, typedef, true)
    }

    /// The names of a declaration after its type, up to the `;`.
    #[inline(never)]
    fn declarators(&mut self, base: Ty, typedef: bool, global: bool) -> Outcome<()> {
        let mut only = true;
        loop {
            let (name, ty) = self.declarator(base.clone())?;
            let Some(name) = name else { break };
            let text = self.word(name).to_string();
            if typedef {
                self.typedef(&text, &ty, name.line)?;
                self.declare(text, Symbol::Typedef(ty));
            } else {
                if global && !self.outline && !self.globals.insert(text.clone()) {
                    return Err(err(name.line, format!("unsupported: '{text}' is declared twice outside of functions, which C++ does not allow; keep one of the two")));
                }
                self.declare(text.clone(), Symbol::Variable(ty.clone()));
                if self.is("=") {
                    let equals = self.next();
                    if !global && !self.switches.is_empty() {
                        let depth = self.scopes.len();
                        if let Some(switch) = self.switches.last_mut().filter(|s| s.depth == depth) {
                            switch.declared.push(text.clone());
                        }
                    }
                    let alone = only && !global;
                    self.initializer(&ty, &text, equals, alone)?;
                }
            }
            if !self.eat(",") {
                break;
            }
            only = false;
        }
        if self.is(";") {
            self.next();
            return Ok(());
        }
        self.expect(";").map(|_| ())
    }

    #[inline(never)]
    fn typedef(&mut self, name: &str, ty: &Ty, line: usize) -> Outcome<()> {
        let own = match ty {
            Ty::Record(id) => Some(Tag::Record(*id)),
            Ty::Enum(id) => Some(Tag::Enum(*id)),
            _ => None,
        };
        if let Some(tag) = self.scopes.last().and_then(|s| s.tags.get(name)) {
            if Some(*tag) != own {
                return Err(err(line, format!("unsupported: '{name}' names both a type and a different struct, union or enum here, and C++ has one name for both; rename one")));
            }
        }
        let name = Some(self.name_of(name));
        match ty {
            Ty::Record(id) if self.records[*id].name.is_none() => self.records[*id].name = name,
            Ty::Enum(id) if self.enums[*id].name.is_none() => self.enums[*id].name = name,
            _ => {}
        }
        Ok(())
    }

    #[inline(never)]
    fn function(&mut self, start: usize, name: Token, result: Ty) -> Outcome<()> {
        self.expect("(")?;
        self.scopes.push(Scope::default());
        let (mut parameters, mut names) = (Vec::new(), Vec::new());
        let empty = self.is(")");
        if self.is("void") && self.ahead(1, ")") {
            self.next();
        }
        while !self.is(")") && self.peek().kind != Kind::End {
            let (base, _) = self.specifiers()?;
            let (name, ty) = self.declarator(base)?;
            let ty = ty.decayed();
            let name = name.map(|t| self.word(t).to_string()).unwrap_or_default();
            names.push(name.clone());
            self.declare(name, Symbol::Variable(ty.clone()));
            parameters.push(ty);
            if !self.eat(",") {
                break;
            }
        }
        self.expect(")")?;
        let text = self.word(name).to_string();
        let defined = self.is("{");
        if self.outline {
            let known = self.functions.get(&text).is_some_and(|f| f.defined || !empty && !defined);
            if !known {
                self.functions.insert(text.clone(), Function { result: result.clone(), parameters, names, defined });
            }
        } else if let Some(known) = self.functions.get(&text).cloned() {
            if !known.defined {
                self.before(start, "extern \"C\" ");
            }
        }
        let scope = self.scopes.pop().unwrap_or_default();
        self.declare(text.clone(), Symbol::Function);
        self.declared.insert(text.clone());
        if !defined {
            self.expect(";")?;
            return Ok(());
        }
        if self.outline {
            self.at = closing(self.source, &self.tokens, self.at) + 1;
            self.at = self.at.min(self.tokens.len() - 1);
            return Ok(());
        }
        self.result = result;
        self.scopes.push(scope);
        self.next();
        let ends = self.statements()?;
        self.scopes.pop();
        let missing = std::mem::take(&mut self.missing).concat();
        if !missing.is_empty() {
            self.before(start, missing + "\n");
        }
        let close = self.expect("}")?;
        if !ends && self.result != Ty::Void && text != "main" {
            // C lets it end here as long as nobody uses the result.
            let nothing = match &self.result {
                Ty::Record(_) => "return {};".to_string(),
                Ty::Enum(_) => format!("return ({})0;", self.type_text(&self.result.clone(), close.line)?),
                _ => "return 0;".into(),
            };
            self.at_the_end(close.start, &nothing);
        }
        Ok(())
    }

    fn parameter_list(&self, function: &Function, line: usize) -> Outcome<String> {
        let mut list = Vec::new();
        for (ty, name) in function.parameters.iter().zip(&function.names) {
            let ty = self.type_text(ty, line)?;
            let space = if ty.ends_with('*') || name.is_empty() { "" } else { " " };
            list.push(format!("{ty}{space}{}", self.name_of(name)));
        }
        Ok(list.join(", "))
    }

    /// A statement in front of the `}` at `close`.
    fn at_the_end(&mut self, close: usize, statement: &str) {
        let line = self.source[..close].rfind('\n').map_or(0, |at| at + 1);
        let indent = &self.source[line..close];
        if indent.trim().is_empty() && line > 0 {
            let text = format!("{indent}    {statement}\n");
            self.after(line, text);
        } else {
            self.before(close, format!("{statement} "));
        }
    }

    // -- first values ------------------------------------------------------

    #[inline(never)]
    fn initializer(&mut self, ty: &Ty, name: &str, equals: Token, alone: bool) -> Outcome<()> {
        if self.is("{") {
            if let (Ty::Record(id), true) = (ty, self.ahead(1, ".")) {
                if self.records[*id].union {
                    return self.union_member(*id, name, equals, alone);
                }
            }
            return self.list(ty);
        }
        if self.text_for(ty)? {
            return Ok(());
        }
        let value = self.full(false)?;
        self.convert(&value, ty, false)
    }

    /// `union U u = {.c = 9};`
    #[inline(never)]
    fn union_member(&mut self, id: usize, name: &str, equals: Token, alone: bool) -> Outcome<()> {
        self.next();
        let dot = self.next();
        let member = self.next();
        let text = self.word(member).to_string();
        let index = self.records[id].members.iter().position(|m| m.0 == text).unwrap_or(0);
        let ty = self.records[id].members.get(index).map_or(Ty::Int, |m| m.1.clone());
        self.uses.push(MemberUse { union: id, member: index, how: Use::Write, line: member.line });
        self.expect("=")?;
        let value = self.peek().start;
        if index == 0 {
            self.replace(dot.start, value, String::new());
            self.item(&ty)?;
            self.eat(",");
            self.expect("}")?;
            return Ok(());
        }
        if !alone || !self.is_scalar(&ty) || self.is("{") {
            return Err(err(
                member.line,
                format!("unsupported: C++ gives a union a first value through its first member only, and '{text}' is another one; assign to .{text} in a statement instead"),
            ));
        }
        self.item(&ty)?;
        let end = self.end();
        self.eat(",");
        let close = self.expect("}")?;
        let value = self.rendered(value, end);
        let from = self.source[..equals.start].trim_end().len();
        let line = self.source[..from].rfind('\n').map_or(0, |at| at + 1);
        let indent: String = self.source[line..].chars().take_while(|c| *c == ' ' || *c == '\t').collect();
        self.replace(from, close.end, format!(";\n{indent}{}.{} = {value}", self.name_of(name), self.name_of(&text)));
        Ok(())
    }

    fn is_scalar(&self, ty: &Ty) -> bool {
        !matches!(ty, Ty::Record(_) | Ty::Array(..))
    }

    /// A string for an array of characters. C++ wants room for its end.
    #[inline(never)]
    fn text_for(&mut self, ty: &Ty) -> Outcome<bool> {
        let Ty::Array(element, size) = ty else { return Ok(false) };
        if self.peek().kind != Kind::Str || !matches!(**element, Ty::Char | Ty::SignedChar | Ty::UnsignedChar) {
            return Ok(false);
        }
        let first = self.peek();
        let mut bytes = Vec::new();
        while self.peek().kind == Kind::Str {
            let t = self.next();
            bytes.extend(literal(self.word(t)));
        }
        if bytes.len() == *size {
            let list: Vec<String> = bytes.iter().map(|b| match (*b, char::from_u32(*b)) {
                (39 | 92, Some(c)) => format!("'\\{c}'"),
                (32..=126, Some(c)) => format!("'{c}'"),
                (n, _) => n.to_string(),
            }).collect();
            let end = self.end();
            self.replace(first.start, end, format!("{{{}}}", list.join(", ")));
        }
        Ok(true)
    }

    /// `{ ... }` for a value of this type.
    #[inline(never)]
    fn list(&mut self, ty: &Ty) -> Outcome<()> {
        let open = self.expect("{")?;
        if self.eat("}") {
            return Ok(());
        }
        if self.is(".") || self.is("[") || self.named_later() {
            return self.named_list(ty, open);
        }
        match ty {
            Ty::Record(_) | Ty::Array(..) => {
                if self.text_for(ty)? {
                    // `char s[3] = {"hi"}`
                } else {
                    let mut waiting = None;
                    self.fill(ty, &mut waiting, true)?;
                }
            }
            _ => self.item(ty)?,
        }
        self.eat(",");
        self.expect("}")?;
        Ok(())
    }

    /// Does a later item of this list say which member it is for?
    fn named_later(&self) -> bool {
        let (mut depth, mut at) = (0usize, self.at);
        while at + 1 < self.tokens.len() {
            match self.word(self.tokens[at]) {
                "(" | "[" | "{" => depth += 1,
                ")" | "]" | "}" if depth == 0 => return false,
                ")" | "]" | "}" => depth -= 1,
                "," if depth == 0 && matches!(self.word(self.tokens[at + 1]), "." | "[") => return true,
                _ => {}
            }
            at += 1;
        }
        false
    }

    /// Items for the parts of an aggregate, in order. `waiting` is a value
    /// that was read and belongs to the first part that takes it.
    #[inline(never)]
    fn fill(&mut self, ty: &Ty, waiting: &mut Option<Value>, first: bool) -> Outcome<()> {
        let parts: Vec<Ty> = match ty {
            Ty::Record(id) if self.records[*id].union => {
                let line = self.line();
                self.uses.push(MemberUse { union: *id, member: 0, how: Use::Write, line });
                self.records[*id].members.iter().take(1).map(|m| m.1.clone()).collect()
            }
            Ty::Record(id) => self.records[*id].members.iter().map(|m| m.1.clone()).collect(),
            _ => Vec::new(),
        };
        let (element, count) = match ty {
            Ty::Array(element, size) => (Some((**element).clone()), *size),
            _ => (None, parts.len()),
        };
        let mut index = 0;
        let mut started = !first || waiting.is_some();
        while index < count {
            if started && waiting.is_none() {
                // The value for the first part came from outside.
                if index > 0 || !first {
                    let more = self.is(",") && !self.ahead(1, "}");
                    if index > 0 && !more {
                        return Ok(());
                    }
                    if index > 0 {
                        self.next();
                    }
                }
            } else if waiting.is_none() && self.is("}") {
                return Ok(());
            }
            started = true;
            let part = element.clone().unwrap_or_else(|| parts[index].clone());
            self.part(&part, waiting)?;
            index += 1;
        }
        Ok(())
    }

    #[inline(never)]
    fn part(&mut self, ty: &Ty, waiting: &mut Option<Value>) -> Outcome<()> {
        if waiting.is_none() {
            if self.is("{") {
                return self.list(ty);
            }
            if self.text_for(ty)? {
                return Ok(());
            }
            *waiting = Some(self.full(false)?);
        }
        if self.is_scalar(ty) {
            let value = waiting.take().expect("a value was read");
            return self.convert(&value, ty, true);
        }
        if waiting.as_ref().is_some_and(|v| v.ty == *ty) {
            *waiting = None;
            return Ok(());
        }
        self.fill(ty, waiting, false)
    }

    /// One item that stands for the whole of `ty`.
    fn item(&mut self, ty: &Ty) -> Outcome<()> {
        if self.is("{") {
            return self.list(ty);
        }
        if self.text_for(ty)? {
            return Ok(());
        }
        let value = self.full(false)?;
        if !self.is_scalar(ty) && value.ty != *ty {
            return Err(err(self.line(), "unsupported: with .member or [index] in a list, C++ needs braces around each struct and array in it; add them"));
        }
        self.convert(&value, ty, true)
    }

    /// `{.y = 2, .x = 1}` and `{[2] = 5}`: C++ goes in order.
    #[inline(never)]
    fn named_list(&mut self, ty: &Ty, open: Token) -> Outcome<()> {
        let parts: Option<Vec<(String, Ty)>> = match ty {
            Ty::Record(id) if self.records[*id].union => {
                return Err(err(open.line, "unsupported: C++ gives a union a first value through its first member only; leave the .member out, or assign to it in a statement"));
            }
            Ty::Record(id) => Some(self.records[*id].members.clone()),
            _ => None,
        };
        let mut texts: Vec<Option<(usize, String, bool)>> = Vec::new();
        let (mut place, mut order) = (0usize, 0usize);
        while !self.is("}") {
            if self.eat(".") {
                let member = self.next();
                let name = self.word(member).to_string();
                place = parts.as_ref().and_then(|p| p.iter().position(|m| m.0 == name)).unwrap_or(0);
                self.expect("=")?;
            } else if self.eat("[") {
                place = self.assignment()?.number.unwrap_or(0) as usize;
                self.expect("]")?;
                self.expect("=")?;
            }
            if place > 255 {
                return Err(err(self.line(), "unsupported: C++ has no [index] in a list, and this one is too far along to write everything before it down"));
            }
            let part = match (&parts, ty) {
                (Some(parts), _) => parts.get(place).map_or(Ty::Int, |p| p.1.clone()),
                (None, Ty::Array(element, _)) => (**element).clone(),
                _ => ty.clone(),
            };
            let start = self.peek().start;
            let from = self.at;
            self.item(&part)?;
            let text = self.rendered(start, self.end());
            let acts = self.tokens[from..self.at].iter().any(|t| matches!(self.word(*t), "(" | "++" | "--"));
            if texts.len() <= place {
                texts.resize(place + 1, None);
            }
            if texts[place].is_some() {
                return Err(err(self.line(), "unsupported: this list gives one part two values; leave one of them out"));
            }
            texts[place] = Some((order, text, acts));
            order += 1;
            place += 1;
            if !self.eat(",") {
                break;
            }
        }
        let close = self.expect("}")?;
        let moved: Vec<usize> = texts.iter().flatten().filter(|t| t.2).map(|t| t.0).collect();
        if moved.windows(2).any(|w| w[0] > w[1]) {
            return Err(err(open.line, "unsupported: C++ works a list out in the order of the members, and this one calls functions in another order; put the values in variables first"));
        }
        let list: Vec<String> = texts.into_iter().map(|t| t.map_or_else(|| "{}".to_string(), |t| t.1)).collect();
        self.replace(open.start, close.end, format!("{{{}}}", list.join(", ")));
        Ok(())
    }

    // -- statements --------------------------------------------------------

    /// Up to the `}`; says whether the end is never reached.
    fn statements(&mut self) -> Outcome<bool> {
        let mut ends = false;
        while !self.is("}") && self.peek().kind != Kind::End {
            if self.is("case") || self.is("default") {
                ends = false;
            }
            let over = self.statement()?;
            ends |= over;
        }
        Ok(ends)
    }

    fn block(&mut self) -> Outcome<bool> {
        self.expect("{")?;
        self.scopes.push(Scope::default());
        let ends = self.statements()?;
        self.last_names = self.scopes.pop().map(|s| s.names.into_keys().collect()).unwrap_or_default();
        self.expect("}")?;
        Ok(ends)
    }

    #[inline(never)]
    fn condition(&mut self) -> Outcome<Value> {
        self.expect("(")?;
        let value = self.full(false)?;
        self.expect(")")?;
        Ok(value)
    }

    fn looped(&mut self) -> Outcome<(bool, bool)> {
        self.breaks.push(false);
        let ends = self.statement();
        let broke = self.breaks.pop().unwrap_or(false);
        Ok((ends?, broke))
    }

    fn statement(&mut self) -> Outcome<bool> {
        let t = self.peek();
        let word = if t.kind == Kind::Id || t.kind == Kind::Punct { self.word(t) } else { "" };
        match word {
            "{" => self.block(),
            ";" => {
                self.next();
                Ok(false)
            }
            "if" => self.if_statement(),
            "while" => {
                self.next();
                let condition = self.condition()?;
                let (_, broke) = self.looped()?;
                Ok(condition.number.is_some_and(|n| n != 0) && !broke)
            }
            "do" => {
                self.next();
                let (_, broke) = self.looped()?;
                self.expect("while")?;
                let condition = self.condition()?;
                self.expect(";")?;
                Ok(condition.number.is_some_and(|n| n != 0) && !broke)
            }
            "for" => self.for_statement(),
            "switch" => self.switch_statement(),
            "case" | "default" => self.label(),
            "return" => self.return_statement(),
            "break" | "continue" => {
                let leaves = self.word(t) == "break";
                self.next();
                self.expect(";")?;
                if let Some(broke) = self.breaks.last_mut().filter(|_| leaves) {
                    *broke = true;
                }
                Ok(true)
            }
            _ if self.type_ahead(0) => {
                let (base, typedef) = self.specifiers()?;
                if !self.eat(";") {
                    self.declarators(base, typedef, false)?;
                }
                Ok(false)
            }
            _ => {
                self.full(true)?;
                self.expect(";")?;
                Ok(false)
            }
        }
    }

    #[inline(never)]
    fn if_statement(&mut self) -> Outcome<bool> {
        self.next();
        self.condition()?;
        let yes = self.statement()?;
        if !self.eat("else") {
            return Ok(false);
        }
        Ok(self.statement()? && yes)
    }

    #[inline(never)]
    fn for_statement(&mut self) -> Outcome<bool> {
        self.next();
        self.expect("(")?;
        self.scopes.push(Scope::default());
        if self.type_ahead(0) {
            let (base, typedef) = self.specifiers()?;
            self.declarators(base, typedef, false)?;
        } else if !self.eat(";") {
            self.full(true)?;
            self.expect(";")?;
        }
        let forever = self.is(";") || self.full(false)?.number.is_some_and(|n| n != 0);
        self.expect(";")?;
        if !self.is(")") {
            self.full(true)?;
        }
        self.expect(")")?;
        let own: BTreeSet<String> = self.scopes.last().map(|s| s.names.keys().cloned().collect()).unwrap_or_default();
        let body = self.peek();
        let braces = self.is("{");
        let (_, broke) = self.looped()?;
        if braces && own.intersection(&self.last_names).next().is_some() {
            // The block may use the name again in C, but not in C++.
            self.before(body.start, "{ ");
            let end = self.end();
            self.after(end, " }");
        }
        self.scopes.pop();
        Ok(forever && !broke)
    }

    #[inline(never)]
    fn switch_statement(&mut self) -> Outcome<bool> {
        self.next();
        let value = self.condition()?;
        let unsigned = matches!(value.ty.promoted(), Ty::Unsigned | Ty::UnsignedLong | Ty::UnsignedLongLong);
        self.switches.push(Switch { unsigned, depth: self.scopes.len() + 1, ..Switch::default() });
        let result = self.looped();
        let switch = self.switches.pop().unwrap_or_default();
        let (ends, broke) = result?;
        Ok(ends && !broke && switch.default)
    }

    #[inline(never)]
    fn label(&mut self) -> Outcome<bool> {
        let label = self.next();
        let last = self.end_of_segment();
        if let Some(start) = last {
            self.after(start, " {");
            let line = self.source[..label.start].rfind('\n').map_or(0, |at| at + 1);
            let indent = &self.source[line..label.start];
            if indent.trim().is_empty() {
                let text = format!("{indent}}}\n");
                self.after(line, text);
            } else {
                self.after(label.start, "} ");
            }
        }
        if self.word(label) == "case" {
            let value = self.full(false)?;
            if self.switches.last().is_some_and(|s| s.unsigned) && value.number.is_some_and(|n| n < 0) {
                self.cast(&value, &Ty::Unsigned)?;
            }
        } else if let Some(switch) = self.switches.last_mut() {
            switch.default = true;
        }
        let start = self.expect(":")?.end;
        if let Some(switch) = self.switches.last_mut() {
            switch.segment = Some(start);
        }
        Ok(false)
    }

    /// C++ does not jump over a variable with a first value. When the last
    /// `case` made one, this says where that case began.
    fn end_of_segment(&mut self) -> Option<usize> {
        let switch = self.switches.last_mut()?;
        let names = std::mem::take(&mut switch.declared);
        let start = switch.segment?;
        if names.is_empty() {
            return None;
        }
        for name in names {
            self.declare(name, Symbol::Closed);
        }
        Some(start)
    }

    #[inline(never)]
    fn return_statement(&mut self) -> Outcome<bool> {
        self.next();
        if !self.is(";") {
            let value = self.full(false)?;
            let result = self.result.clone();
            self.convert(&value, &result, false)?;
        }
        self.expect(";")?;
        Ok(true)
    }

    // -- expressions -------------------------------------------------------

    /// A whole expression; `unused` when nobody looks at its value.
    #[inline(never)]
    fn full(&mut self, unused: bool) -> Outcome<Value> {
        let start = self.peek();
        let outer = (self.old_values, self.unused);
        self.old_values = 0;
        self.unused = unused.then_some(start.start);
        let value = self.assignment();
        let old = self.old_values;
        (self.old_values, self.unused) = outer;
        let value = value?;
        if old > usize::from(unused && value.old) {
            return Err(err(start.line, "unsupported: this uses the old value of an enum that ++ or -- changes, which C++ does not have; do the step in a statement of its own"));
        }
        Ok(value)
    }

    fn assignment(&mut self) -> Outcome<Value> {
        let left = self.binary(0)?;
        let t = self.peek();
        if t.kind != Kind::Punct {
            return Ok(left);
        }
        match self.word(t) {
            "=" => self.assign(left),
            "+=" | "-=" | "*=" | "/=" | "%=" | "&=" | "|=" | "^=" | "<<=" | ">>=" => self.assign_with(left),
            _ => Ok(left),
        }
    }

    fn mark(&mut self, value: &Value, how: Use) {
        for index in &value.members {
            self.uses[*index].how = how;
        }
    }

    fn assign(&mut self, left: Value) -> Outcome<Value> {
        self.next();
        self.mark(&left, Use::Write);
        let right = self.assignment()?;
        self.convert(&right, &left.ty, false)?;
        Ok(Value { start: left.start, end: right.end, ty: left.ty, number: None, zero: false, tight: false, pure: false, members: Vec::new(), old: false })
    }

    #[inline(never)]
    fn assign_with(&mut self, left: Value) -> Outcome<Value> {
        let operator = self.next();
        self.mark(&left, Use::Both);
        let right = self.assignment()?;
        if let Ty::Enum(_) = left.ty {
            if !left.pure {
                return Err(self.not_twice(operator.line));
            }
            let text = self.type_text(&left.ty, operator.line)?;
            if let Ty::Enum(id) = left.ty {
                self.enums[id].any = true;
            }
            let target = self.rendered(left.start, left.end);
            let word = self.word(operator).trim_end_matches('=').to_string();
            self.change(operator.start, operator.end, Order::Instead, format!("= ({text})({target} {word}"));
            if !right.tight {
                self.before(right.start, "(");
                self.after(right.end, ")");
            }
            self.after(right.end, ")");
        }
        Ok(Value { start: left.start, end: right.end, ty: left.ty, number: None, zero: false, tight: false, pure: false, members: Vec::new(), old: false })
    }

    fn not_twice(&self, line: usize) -> TranslateError {
        err(line, "unsupported: C++ has no ++, -- or += for an enum, and written out this would work out its place twice; put the place in a variable first")
    }

    fn level(word: &str) -> Option<usize> {
        Some(match word {
            "||" => 1,
            "&&" => 2,
            "|" => 3,
            "^" => 4,
            "&" => 5,
            "==" | "!=" => 6,
            "<" | "<=" | ">" | ">=" => 7,
            "<<" | ">>" => 8,
            "+" | "-" => 9,
            "*" | "/" | "%" => 10,
            _ => return None,
        })
    }

    fn binary(&mut self, least: usize) -> Outcome<Value> {
        let mut left = self.unary()?;
        loop {
            let t = self.peek();
            let level = if t.kind == Kind::Punct { Self::level(self.word(t)) } else { None };
            let Some(level) = level.filter(|l| *l > least) else { return Ok(left) };
            self.next();
            let right = self.binary(level)?;
            left = self.joined(t, left, right)?;
        }
    }

    #[inline(never)]
    fn joined(&mut self, operator: Token, left: Value, right: Value) -> Outcome<Value> {
        let word = self.word(operator).to_string();
        let (a, b) = (left.ty.decayed(), right.ty.decayed());
        let compares = matches!(word.as_str(), "==" | "!=" | "<" | "<=" | ">" | ">=");
        let ty = match (&a, &b) {
            _ if compares || matches!(word.as_str(), "&&" | "||") => Ty::Bool,
            (Ty::Pointer(_), Ty::Pointer(_)) => Ty::Long,
            (Ty::Pointer(_), _) => a.clone(),
            (_, Ty::Pointer(_)) => b.clone(),
            _ if matches!(word.as_str(), "<<" | ">>") => a.promoted(),
            _ => {
                let (a, b) = (a.promoted(), b.promoted());
                [Ty::UnsignedLongLong, Ty::LongLong, Ty::UnsignedLong, Ty::Long, Ty::Unsigned]
                    .into_iter()
                    .find(|t| *t == a || *t == b)
                    .unwrap_or(Ty::Int)
            }
        };
        if compares {
            if let (Ty::Pointer(x), Ty::Pointer(y)) = (&a, &b) {
                let letters = |t: &Ty| matches!(t, Ty::Char | Ty::Letter);
                if x != y && **x != Ty::Void && **y != Ty::Void && !(letters(x) && letters(y)) {
                    self.cast(&right, &if **y == Ty::Letter { Ty::Letter.pointer() } else { a.clone() })?;
                }
            }
        }
        let number = match (left.number, right.number) {
            (Some(x), Some(y)) => calculated(&word, x, y).map(|n| kept(n, &ty)),
            _ => None,
        };
        Ok(Value {
            start: left.start,
            end: right.end,
            ty,
            number: number.flatten(),
            zero: false,
            tight: false,
            pure: left.pure && right.pure,
            members: Vec::new(),
            old: false,
        })
    }

    /// Is `(` followed by a type?
    fn cast_ahead(&self) -> bool {
        self.is("(") && self.type_ahead(1)
    }

    /// `int *` between brackets.
    #[inline(never)]
    fn type_name(&mut self) -> Outcome<Ty> {
        self.expect("(")?;
        let (base, _) = self.specifiers()?;
        let ty = self.declarator(base)?.1;
        self.expect(")")?;
        Ok(ty)
    }

    fn unary(&mut self) -> Outcome<Value> {
        let t = self.peek();
        if t.kind == Kind::Punct {
            if self.cast_ahead() {
                return self.cast_expression(t);
            }
            if matches!(self.word(t), "+" | "-" | "!" | "~" | "*" | "&") {
                self.next();
                let value = self.unary()?;
                return self.prefixed(t, value);
            }
            if matches!(self.word(t), "++" | "--") {
                self.next();
                let value = self.unary()?;
                return self.step(t, value, true);
            }
        } else if self.is("sizeof") {
            return self.size_of(t);
        }
        self.postfix()
    }

    fn cast_expression(&mut self, open: Token) -> Outcome<Value> {
        let ty = self.type_name()?;
        let value = self.unary()?;
        self.cast_value(open, ty, value)
    }

    #[inline(never)]
    fn cast_value(&mut self, open: Token, ty: Ty, value: Value) -> Outcome<Value> {
        if let Ty::Enum(id) = ty {
            self.enums[id].any = true;
        }
        if let (Ty::Pointer(to), Ty::Pointer(from)) = (&ty, &value.ty.decayed()) {
            let bytes = matches!(**to, Ty::Void | Ty::Char | Ty::SignedChar | Ty::UnsignedChar);
            if matches!(**from, Ty::Record(id) if self.has_union(id)) && !bytes && to != from {
                return Err(err(open.line, "unsupported: this looks at a union through a pointer to another type, which C does and C++ does not allow"));
            }
        }
        let number = value.number.and_then(|n| {
            let (low, high) = ty.limits(false)?;
            Some((n - low).rem_euclid(high - low + 1) + low)
        });
        Ok(Value { start: open.start, ty, number, zero: false, tight: true, members: Vec::new(), old: false, ..value })
    }

    fn has_union(&self, id: usize) -> bool {
        let record = &self.records[id];
        record.union
            || record.members.iter().any(|(_, ty)| {
                let mut ty = ty;
                while let Ty::Array(element, _) = ty {
                    ty = element;
                }
                matches!(ty, Ty::Record(inner) if *inner != id && self.has_union(*inner))
            })
    }

    #[inline(never)]
    fn prefixed(&mut self, operator: Token, value: Value) -> Outcome<Value> {
        let word = self.word(operator).to_string();
        let ty = match word.as_str() {
            "*" => match value.ty.decayed() {
                Ty::Pointer(inner) => *inner,
                other => other,
            },
            "&" => {
                self.mark(&value, Use::Both);
                value.ty.clone().pointer()
            }
            "!" => Ty::Bool,
            _ => value.ty.promoted(),
        };
        let number = value.number.and_then(|n| match word.as_str() {
            "-" => kept(-n, &ty),
            "~" => kept(-1 - n, &ty),
            "+" => Some(n),
            "!" => Some((n == 0).into()),
            _ => None,
        });
        Ok(Value { start: operator.start, end: value.end, ty, number, zero: false, tight: true, pure: value.pure, members: Vec::new(), old: false })
    }

    /// `++` and `--`, which C++ does not have for an enum.
    #[inline(never)]
    fn step(&mut self, operator: Token, value: Value, first: bool) -> Outcome<Value> {
        self.mark(&value, Use::Both);
        if value.ty == Ty::Bool {
            return Err(err(operator.line, "unsupported: C++ has no ++ and -- for a bool; use = instead"));
        }
        let (start, end) = if first { (operator.start, value.end) } else { (value.start, operator.end) };
        let mut old = false;
        if let Ty::Enum(id) = value.ty {
            if !value.pure {
                return Err(self.not_twice(operator.line));
            }
            self.enums[id].any = true;
            let sign = if self.word(operator) == "++" { "+" } else { "-" };
            let target = self.rendered(value.start, value.end);
            let text = self.type_text(&value.ty, operator.line)?;
            let whole = format!("{target} = ({text})({target} {sign} 1)");
            let alone = self.unused == Some(start) && (self.is(";") || self.is(")"));
            self.replace(start, end, if alone { whole } else { format!("({whole})") });
            if !first {
                old = true;
                self.old_values += 1;
            }
        }
        Ok(Value { start, end, ty: value.ty, number: None, zero: false, tight: true, pure: false, members: Vec::new(), old })
    }

    #[inline(never)]
    fn size_of(&mut self, word: Token) -> Outcome<Value> {
        self.next();
        let (uses, functions) = (self.uses.len(), self.old_values);
        if self.cast_ahead() {
            self.type_name()?;
        } else {
            let value = self.unary()?;
            if value.ty == Ty::Bool {
                // A comparison is an int in C and a bool in C++.
                self.before(value.start, "((int)");
                self.after(value.end, ")");
            }
        }
        // Nothing is worked out.
        self.uses.truncate(uses);
        self.old_values = functions;
        Ok(Value { start: word.start, end: self.end(), ty: Ty::UnsignedLong, number: None, zero: false, tight: true, pure: true, members: Vec::new(), old: false })
    }

    fn postfix(&mut self) -> Outcome<Value> {
        let mut value = self.primary()?;
        loop {
            let t = self.peek();
            if t.kind != Kind::Punct {
                return Ok(value);
            }
            value = match self.word(t) {
                "[" => {
                    self.next();
                    let index = self.assignment()?;
                    self.expect("]")?;
                    self.indexed(value, index)
                }
                "." | "->" => self.member(value)?,
                "++" | "--" => {
                    self.next();
                    self.step(t, value, false)?
                }
                _ => return Ok(value),
            };
        }
    }

    #[inline(never)]
    fn indexed(&mut self, value: Value, index: Value) -> Value {
        let array = matches!(value.ty, Ty::Array(..));
        if array {
            // One element, and not the address of the whole array.
            self.mark(&value, Use::Read);
        }
        let ty = match (value.ty.decayed(), index.ty.decayed()) {
            (Ty::Pointer(inner), _) | (_, Ty::Pointer(inner)) => *inner,
            (other, _) => other,
        };
        let members = if array { value.members } else { Vec::new() };
        Value { start: value.start, end: self.end(), ty, number: None, zero: false, tight: true, pure: value.pure && index.pure, members, old: false }
    }

    #[inline(never)]
    fn member(&mut self, value: Value) -> Outcome<Value> {
        let arrow = self.next();
        let arrow = self.word(arrow) == "->";
        let name = self.next();
        let mut members = if arrow { Vec::new() } else { value.members.clone() };
        let record = match (&value.ty, arrow) {
            (Ty::Record(id), _) => Some(*id),
            (other, true) => match other.decayed() {
                Ty::Pointer(inner) => match *inner {
                    Ty::Record(id) => Some(id),
                    _ => None,
                },
                _ => None,
            },
            _ => None,
        };
        let text = self.word(name).to_string();
        let found = record.and_then(|id| {
            let index = self.records[id].members.iter().position(|m| m.0 == text)?;
            Some((id, index, self.records[id].members[index].1.clone()))
        });
        let Some((id, index, ty)) = found else {
            return Err(err(name.line, format!("unsupported: this cannot be translated from C to C++ yet: no type is known for '{text}'")));
        };
        if self.records[id].union {
            members.push(self.uses.len());
            let how = if matches!(ty, Ty::Array(..)) { Use::Both } else { Use::Read };
            self.uses.push(MemberUse { union: id, member: index, how, line: name.line });
        }
        Ok(Value { start: value.start, end: name.end, ty, number: None, zero: false, tight: true, pure: value.pure, members, old: false })
    }

    fn primary(&mut self) -> Outcome<Value> {
        let t = self.next();
        if t.kind == Kind::Punct {
            if self.word(t) == "(" {
                let value = self.assignment()?;
                let close = self.expect(")")?;
                return Ok(Value { start: t.start, end: close.end, tight: true, ..value });
            }
            return Err(err(t.line, format!("unsupported: this cannot be translated from C to C++ yet: '{}'", self.word(t))));
        }
        if t.kind == Kind::Id && self.is("(") {
            return self.call(t);
        }
        self.leaf(t)
    }

    #[inline(never)]
    fn leaf(&mut self, t: Token) -> Outcome<Value> {
        let text = self.word(t).to_string();
        let mut value =
            Value { start: t.start, end: t.end, ty: Ty::Int, number: None, zero: false, tight: true, pure: true, members: Vec::new(), old: false };
        match t.kind {
            Kind::Num => {
                let lower = text.to_ascii_lowercase();
                let digits = lower.trim_end_matches(['u', 'l']);
                let n = match digits {
                    d if d.starts_with("0x") => i128::from_str_radix(&d[2..], 16),
                    d if d.starts_with("0b") => i128::from_str_radix(&d[2..], 2),
                    d if d.len() > 1 && d.starts_with('0') => i128::from_str_radix(&d[1..], 8),
                    d => d.parse(),
                }
                .unwrap_or(i128::from(i64::MAX));
                let suffix = &lower[digits.len()..];
                let decimal = !digits.starts_with('0') || digits.len() == 1;
                value.ty = match (suffix.contains('u'), suffix.matches('l').count()) {
                    (true, 2) => Ty::UnsignedLongLong,
                    (false, 2) => Ty::LongLong,
                    (true, 1) => Ty::UnsignedLong,
                    (false, 1) => Ty::Long,
                    (true, _) if n <= u32::MAX.into() => Ty::Unsigned,
                    (true, _) => Ty::UnsignedLongLong,
                    _ if n <= i32::MAX.into() => Ty::Int,
                    _ if n <= u32::MAX.into() && !decimal => Ty::Unsigned,
                    _ => Ty::LongLong,
                };
                value.number = Some(n);
                value.zero = n == 0;
            }
            Kind::Chr => {
                value.ty = Ty::Char;
                value.number = literal(&text).first().map(|n| i128::from(*n));
            }
            Kind::Str => {
                while self.peek().kind == Kind::Str {
                    value.end = self.next().end;
                }
                value.ty = Ty::Letter.pointer();
            }
            _ => match (self.find(&text), text.as_str()) {
                (Some(Symbol::Variable(ty)), _) => value.ty = ty,
                (Some(Symbol::Constant(n, id)), _) => {
                    value.number = Some(n);
                    value.ty = Ty::Enum(id);
                    let prefix = self.prefix(self.enums[id].outer, t.line)?;
                    if !prefix.is_empty() {
                        self.before(t.start, prefix);
                    }
                }
                (Some(Symbol::Closed), _) => {
                    return Err(err(
                        t.line,
                        format!("unsupported: '{text}' gets its first value in one case and is used in another, and C++ does not jump past that; declare it before the switch"),
                    ))
                }
                (None, "NULL") => {
                    value.zero = true;
                    value.number = Some(0);
                    self.change(t.start, t.end, Order::Instead, "nullptr");
                }
                (None, "true" | "false") => {
                    value.ty = Ty::Bool;
                    value.number = Some((text == "true").into());
                }
                (None, "INT32_MAX") => value.number = Some(i32::MAX.into()),
                (None, "INT32_MIN") => value.number = Some(i32::MIN.into()),
                (None, "UINT32_MAX") => (value.ty, value.number) = (Ty::Unsigned, Some(u32::MAX.into())),
                (None, "EXIT_SUCCESS" | "EXIT_FAILURE") => value.number = Some((text == "EXIT_FAILURE").into()),
                _ => return Err(err(t.line, format!("unsupported: '{text}' is declared further down, and C++ needs that before it is used; move it up"))),
            },
        }
        Ok(value)
    }

    fn call(&mut self, name: Token) -> Outcome<Value> {
        self.next();
        let known = self.called(name)?;
        let mut index = 0;
        while !self.is(")") {
            let value = self.assignment()?;
            self.passed(&known, index, &value)?;
            index += 1;
            if !self.eat(",") {
                break;
            }
        }
        let close = self.expect(")")?;
        let ty = known.map_or(Ty::Int, |f| f.result);
        Ok(Value { start: name.start, end: close.end, ty, number: None, zero: false, tight: true, pure: false, members: Vec::new(), old: false })
    }

    #[inline(never)]
    fn passed(&mut self, known: &Option<Function>, index: usize, value: &Value) -> Outcome<()> {
        match known.as_ref().and_then(|f| f.parameters.get(index)).cloned() {
            Some(ty) => self.convert(value, &ty, false),
            None if known.is_some() => {
                let line = self.line();
                Err(err(line, "unsupported: this passes a value the function was not declared with, which C++ does not allow; write its parameters into the declaration"))
            }
            None => Ok(()),
        }
    }

    /// The function behind a name, declared before it is called.
    #[inline(never)]
    fn called(&mut self, name: Token) -> Outcome<Option<Function>> {
        let text = self.word(name).to_string();
        let Some(function) = self.functions.get(&text).cloned() else {
            if PRINTERS.contains(&text.as_str()) {
                return Ok(None);
            }
            return Err(err(name.line, format!("call to undefined function '{text}'")));
        };
        if text == "main" {
            return Err(err(name.line, "unsupported: C++ does not allow a program to call its own main; put the work in another function"));
        }
        if !self.declared.contains(&text) {
            let (start, later) = (self.function_start, "unsupported: this calls a function that comes later and works with a struct that comes later as well; move them up");
            for ty in std::iter::once(&function.result).chain(&function.parameters) {
                let mut inner = ty;
                while let Ty::Pointer(to) = inner {
                    inner = to;
                }
                let place = match inner {
                    Ty::Record(id) => self.records[*id].defined,
                    Ty::Enum(id) => Some(self.enums[*id].open),
                    _ => Some(0),
                };
                if place.is_none_or(|at| at > start) {
                    return Err(err(name.line, later));
                }
            }
            let result = self.type_text(&function.result, name.line)?;
            let list = self.parameter_list(&function, name.line)?;
            let space = if result.ends_with('*') { "" } else { " " };
            let text = self.name_of(&text);
            self.missing.push(format!("{result}{space}{text}({list});\n"));
            let text = self.word(name).to_string();
            self.declared.insert(text);
        }
        Ok(Some(function))
    }

    // -- at the end ----------------------------------------------------------

    /// An enum that takes numbers from calculations holds any int, as in C.
    fn enum_sizes(&mut self) {
        let places: Vec<usize> = self.enums.iter().filter(|e| e.any && e.open > 0).map(|e| e.open).collect();
        for open in places {
            let space = if self.source[..open].ends_with(char::is_whitespace) { "" } else { " " };
            self.before(open, format!("{space}: int "));
        }
    }

    /// C reads the bytes of a union as whichever member is asked for. C++
    /// only has the member written last, and which one that is shows for
    /// sure when the program uses a single member.
    fn unions(&self) -> Outcome<()> {
        for (id, record) in self.records.iter().enumerate().filter(|(_, r)| r.union) {
            let of = |how: Use| self.uses.iter().filter(move |u| u.union == id && (u.how == how || u.how == Use::Both));
            for read in of(Use::Read) {
                let other = of(Use::Write).find(|w| w.member != read.member);
                let written = of(Use::Write).any(|w| w.member == read.member);
                let name = |member: usize| record.members.get(member).map_or("", |m| m.0.as_str());
                if let Some(other) = other {
                    return Err(err(
                        read.line,
                        format!(
                            "unsupported: this reads the union member '{}', and line {} writes '{}'; C reads the same bytes again, but C++ only has the member that was written last",
                            name(read.member),
                            other.line,
                            name(other.member)
                        ),
                    ));
                }
                if !written && read.member != 0 {
                    return Err(err(
                        read.line,
                        format!("unsupported: this reads the union member '{}', which nothing writes; C++ only has the member that was written last", name(read.member)),
                    ));
                }
            }
        }
        Ok(())
    }
}

/// The number that is left in a type, when that is certain.
fn kept(n: i128, ty: &Ty) -> Option<i128> {
    let (low, high) = ty.limits(false)?;
    match ty {
        Ty::Unsigned => Some(n.rem_euclid(high + 1)),
        _ => (low..=high).contains(&n).then_some(n),
    }
}

fn calculated(operator: &str, a: i128, b: i128) -> Option<i128> {
    Some(match operator {
        "+" => a + b,
        "-" => a - b,
        "*" => a.checked_mul(b)?,
        "/" => a.checked_div(b)?,
        "%" => a.checked_rem(b)?,
        "<<" if (0..32).contains(&b) => a << b,
        ">>" if (0..32).contains(&b) => a >> b,
        "&" => a & b,
        "|" => a | b,
        "^" => a ^ b,
        "==" => (a == b).into(),
        "!=" => (a != b).into(),
        "<" => (a < b).into(),
        "<=" => (a <= b).into(),
        ">" => (a > b).into(),
        ">=" => (a >= b).into(),
        "&&" => (a != 0 && b != 0).into(),
        "||" => (a != 0 || b != 0).into(),
        _ => return None,
    })
}
