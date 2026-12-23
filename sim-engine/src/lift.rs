//! Assembly-to-C lifter (Run U1): RV32IM assembly to compilable C.
//!
//! The reverse of `c_to_asm`. Input is the assembler's own instruction list
//! (`assemble`), so there is no second parser. Output stays inside the C
//! subset `c_to_asm` accepts, so every complete lift can be compiled back
//! and run against the original (tests/asm_lift.rs does exactly that).
//!
//! Since Run U2 this is the only RV32 assembly-to-C path: the CLI
//! (`translate --from rv32 --to c`), the wasm export and the simulator's C
//! view all call it. RV64 keeps the pseudocode view in `asm64_to_c`.
//!
//! Correctness rule: a function is either lifted to C that means the same
//! thing, or kept whole as a commented block of its original assembly with
//! `complete = false` and a warning naming the line. Nothing in between.

mod frame;

use crate::assembler::{abi_name, assemble, AsmInstr, Op, Program};
use frame::{Access, Escape, Plan};
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fmt;

/// Which registers count as the program's result when it ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Outputs {
    /// Only `main`'s return value (a0), the C translator's convention. The round-trip
    /// tests use this: the lifted C must compile back to the same a0.
    #[default]
    ReturnValue,
    /// Every register the program writes, as the simulator's register view shows them.
    /// Locals keep their register names, every write stays, and the C ends with a
    /// comment listing the registers the program leaves set.
    Registers,
    /// `Registers` when the program has no `main` label or never returns from it
    /// (a simulator program that ends with `ecall` or runs off its end), else `ReturnValue`.
    Auto,
}

/// Options for [`lift_to_c`].
#[derive(Debug, Clone)]
pub struct LiftOptions {
    /// Label to start from; `None` starts at the first instruction.
    pub entry: Option<String>,
    /// Upper bound on basic blocks across the program; larger inputs are kept as assembly.
    pub max_blocks: usize,
    /// The observed outputs (see [`Outputs`]).
    pub outputs: Outputs,
}

impl Default for LiftOptions {
    fn default() -> Self {
        Self { entry: None, max_blocks: 4096, outputs: Outputs::ReturnValue }
    }
}

impl LiftOptions {
    /// What the CLI and the simulator's C view use: `Outputs::Auto`.
    pub fn simulator() -> Self {
        Self { outputs: Outputs::Auto, ..Self::default() }
    }
}

/// One C output line and the 1-based assembly source lines it came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LineMap {
    pub c_line: u32,
    pub asm_lines: Vec<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LiftWarning {
    pub asm_line: u32,
    pub message: String,
}

#[derive(Debug, Clone)]
pub struct LiftResult {
    pub c: String,
    /// True when every function was lifted to C (nothing kept as commented assembly).
    pub complete: bool,
    pub warnings: Vec<LiftWarning>,
    pub line_map: Vec<LineMap>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LiftError {
    pub line: usize,
    pub message: String,
}

impl fmt::Display for LiftError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "line {}: {}", self.line, self.message)
    }
}

// ───────────────────────── expressions ─────────────────────────

/// One data label's bytes, emitted as a C global in source order so the
/// compiled-back program has the same data addresses.
#[derive(Debug, Clone)]
struct Region {
    name: String,
    start: u32,
    len: u32,
    /// 4-byte aligned and sized: an int array (or a scalar when one word)
    word: bool,
}

/// Rendering context for one function: data regions and the locals typed `unsigned`.
#[derive(Default)]
struct Rcx {
    regions: Vec<Region>,
    data_len: u32,
    unsigned: HashSet<String>,
    signed_use: RefCell<HashSet<String>>,
    unsigned_use: RefCell<HashSet<String>>,
    /// `Outputs::Registers`: the registers the entry function's final ecall reads.
    observed: Option<Vec<u8>>,
    /// The program prints, so a0 is not one of `observed`; its last value
    /// is still what `main` returns.
    prints: bool,
    /// Frame mode with a split frame: the declared objects (`None`: one `frame` array).
    split: Option<Plan>,
    /// Flat frame mode: frame addresses used as values, seen while rendering.
    escapes: RefCell<Vec<Escape>>,
    /// Split rendering met a frame address outside every object.
    split_fail: Cell<bool>,
}

thread_local! {
    static RCX: RefCell<Rcx> = RefCell::new(Rcx::default());
}

fn region_of(rcx: &Rcx, abs: u32) -> Option<(&Region, u32)> {
    let off = abs.checked_sub(crate::DATA_BASE)?;
    if off > rcx.data_len {
        return None;
    }
    rcx.regions
        .iter()
        .find(|r| off >= r.start && off < r.start + r.len)
        .or_else(|| rcx.regions.iter().rev().find(|r| off == r.start + r.len))
        .map(|r| (r, off - r.start))
}

fn addr_in_data(abs: u32) -> bool {
    RCX.with(|c| region_of(&c.borrow(), abs).is_some())
}

/// Inside the data area but past the program's data image (inputs the grader preloads).
fn addr_free(abs: u32) -> bool {
    RCX.with(|c| {
        let c = c.borrow();
        abs >= crate::DATA_BASE + c.data_len && abs < crate::DATA_BASE + crate::DATA_SIZE
    })
}

fn is_unsigned_local(name: &str) -> bool {
    RCX.with(|c| c.borrow().unsigned.contains(name))
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum E {
    Const(i32),
    Var(String),
    /// Value that must not be read (clobbered by a call, or restored from a save slot).
    Poison,
    /// Signedness-neutral operator: + - * & | ^ << == !=
    Bin(&'static str, Box<E>, Box<E>),
    /// Signed operator: < <= > >= / % >>
    S(&'static str, Box<E>, Box<E>),
    /// Unsigned operator: < >= / % >>
    U(&'static str, Box<E>, Box<E>),
    Not(Box<E>),
    Neg(Box<E>),
    /// Memory at an address (type, address); a data address renders as indexing.
    Load(&'static str, Box<E>),
    /// Absolute data-segment address (from la / auipc+addi / li).
    Addr(u32),
    /// Frame mode: address of byte k of the function's stack frame (0 = sp after the prologue).
    Frame(i32),
}

fn prec(op: &str) -> u8 {
    match op {
        "*" | "/" | "%" => 10,
        "+" | "-" => 9,
        "<<" | ">>" => 8,
        "<" | "<=" | ">" | ">=" => 7,
        "==" | "!=" => 6,
        "&" => 5,
        "^" => 4,
        "|" => 3,
        _ => 0,
    }
}

fn is_rel(op: &str) -> bool {
    matches!(op, "<" | "<=" | ">" | ">=" | "==" | "!=")
}

fn neg_rel(op: &'static str) -> &'static str {
    match op {
        "<" => ">=",
        ">=" => "<",
        ">" => "<=",
        "<=" => ">",
        "==" => "!=",
        _ => "==",
    }
}

impl E {
    fn bin(op: &'static str, a: E, b: E) -> E {
        // Constant folding with RISC-V (wrapping) semantics; only for ops whose C meaning is identical.
        if let (E::Const(x), E::Const(y)) = (&a, &b) {
            let (x, y) = (*x, *y);
            let v = match op {
                "+" => Some(x.wrapping_add(y)),
                "-" => Some(x.wrapping_sub(y)),
                "*" => Some(x.wrapping_mul(y)),
                "&" => Some(x & y),
                "|" => Some(x | y),
                "^" => Some(x ^ y),
                "<<" if (0..32).contains(&y) => Some(x.wrapping_shl(y as u32)),
                _ => None,
            };
            if let Some(v) = v {
                return E::Const(v);
            }
        }
        match (op, &a, &b) {
            ("+", E::Addr(x), E::Const(k)) | ("+", E::Const(k), E::Addr(x)) => return E::Addr(x.wrapping_add(*k as u32)),
            ("-", E::Addr(x), E::Const(k)) => return E::Addr(x.wrapping_sub(*k as u32)),
            _ => {}
        }
        match (op, &b) {
            ("+" | "-" | "|" | "^" | "<<", E::Const(0)) => return a,
            ("+", E::Const(k)) if *k < 0 && *k != i32::MIN => return E::Bin("-", Box::new(a), Box::new(E::Const(-k))),
            _ => {}
        }
        if op == "+" {
            if let E::Const(0) = a {
                return b;
            }
        }
        E::Bin(op, Box::new(a), Box::new(b))
    }

    fn s(op: &'static str, a: E, b: E) -> E {
        if op == ">>" && b == E::Const(0) {
            return a;
        }
        E::S(op, Box::new(a), Box::new(b))
    }

    fn u(op: &'static str, a: E, b: E) -> E {
        E::U(op, Box::new(a), Box::new(b))
    }

    fn kids(&self) -> Vec<&E> {
        match self {
            E::Bin(_, a, b) | E::S(_, a, b) | E::U(_, a, b) => vec![a, b],
            E::Not(a) | E::Neg(a) | E::Load(_, a) => vec![a],
            _ => vec![],
        }
    }

    fn uses(&self, name: &str) -> bool {
        matches!(self, E::Var(v) if v == name) || self.kids().iter().any(|k| k.uses(name))
    }

    fn has_load(&self) -> bool {
        matches!(self, E::Load(..)) || self.kids().iter().any(|k| k.has_load())
    }

    fn has_frame(&self) -> bool {
        matches!(self, E::Frame(_)) || self.kids().iter().any(|k| k.has_frame())
    }

    /// A frame address used as a value here (one inside a load's address is that load's).
    fn has_bare_frame(&self) -> bool {
        match self {
            E::Frame(_) => true,
            E::Load(..) => false,
            _ => self.kids().iter().any(|k| k.has_bare_frame()),
        }
    }

    fn has_poison(&self) -> bool {
        matches!(self, E::Poison) || self.kids().iter().any(|k| k.has_poison())
    }

    /// Every data address inside lies in the data segment (text addresses would move in a round trip).
    fn addrs_ok(&self) -> bool {
        match self {
            E::Addr(a) => addr_in_data(*a),
            _ => self.kids().iter().all(|k| k.addrs_ok()),
        }
    }

    fn negate(self) -> E {
        match self {
            E::Bin(op, a, b) if is_rel(op) => E::Bin(neg_rel(op), a, b),
            E::S(op, a, b) if is_rel(op) => E::S(neg_rel(op), a, b),
            E::U(op, a, b) if is_rel(op) => E::U(neg_rel(op), a, b),
            E::Not(a) if a.is_bool() => *a,
            other => E::Not(Box::new(other)),
        }
    }

    fn is_bool(&self) -> bool {
        match self {
            E::Bin(op, ..) | E::S(op, ..) | E::U(op, ..) => is_rel(op),
            E::Not(_) => true,
            _ => false,
        }
    }

    /// `x == 0` / `x != 0` where x is already 0/1 simplify to `!x` / `x`.
    fn compare_zero(op: &'static str, a: E) -> E {
        if a.is_bool() {
            return if op == "!=" { a } else { a.negate() };
        }
        E::Bin(op, Box::new(a), Box::new(E::Const(0)))
    }

    fn is_unsigned(&self, rcx: &Rcx) -> bool {
        match self {
            E::Var(v) => rcx.unsigned.contains(v),
            E::U(op, ..) => !is_rel(op),
            E::Bin(op, a, b) => match *op {
                "==" | "!=" => false,
                "<<" => a.is_unsigned(rcx),
                _ => a.is_unsigned(rcx) || b.is_unsigned(rcx),
            },
            E::Neg(a) => a.is_unsigned(rcx),
            _ => false,
        }
    }

    fn render(&self) -> String {
        RCX.with(|c| {
            let c = c.borrow();
            if c.split.is_none() {
                collect_escapes(self, &c.escapes);
            }
            self.render_prec(0, &c)
        })
    }

    fn render_prec(&self, min: u8, rcx: &Rcx) -> String {
        let paren = |p: u8, s: String| if p < min { format!("({s})") } else { s };
        if let Some(plan) = &rcx.split {
            match self {
                E::Load(t, a) if a.has_frame() => {
                    if let Some(parts) = frame_parts(a) {
                        return split_load(t, &parts, plan, rcx);
                    }
                }
                E::Frame(_) | E::Bin("+" | "-", ..) => {
                    if let Some(parts) = frame_parts(self) {
                        return split_value(&parts, plan, rcx).render_prec(min, rcx);
                    }
                }
                _ => {}
            }
        }
        match self {
            E::Frame(k) => match *k {
                0 => "(int)frame".to_string(),
                k if k < 0 => paren(9, format!("(int)frame - {}", -(k as i64))),
                k => paren(9, format!("(int)frame + {k}")),
            },
            E::Const(v) => {
                if *v == i32::MIN {
                    "(-2147483647 - 1)".to_string()
                } else if *v < 0 && min > 10 {
                    format!("({v})")
                } else {
                    v.to_string()
                }
            }
            E::Var(v) => v.clone(),
            E::Poison => "0".to_string(),
            E::Bin(op, a, b) => {
                let p = prec(op);
                paren(p, format!("{} {} {}", a.render_prec(p, rcx), op, b.render_prec(p + 1, rcx)))
            }
            E::S(op, a, b) | E::U(op, a, b) => {
                let signed = matches!(self, E::S(..));
                let p = prec(op);
                let rec = |x: &E| {
                    if let E::Var(v) = x {
                        if signed {
                            rcx.signed_use.borrow_mut().insert(v.clone());
                        } else {
                            rcx.unsigned_use.borrow_mut().insert(v.clone());
                        }
                    }
                };
                rec(a);
                if *op != ">>" {
                    rec(b);
                }
                let (au, bu) = (a.is_unsigned(rcx), b.is_unsigned(rcx));
                let side = |x: &E, cast: bool, pp: u8| {
                    if cast {
                        format!("({}){}", if signed { "int" } else { "unsigned" }, x.render_prec(11, rcx))
                    } else {
                        x.render_prec(pp, rcx)
                    }
                };
                // Signed: undo an unsigned operand. Unsigned: one unsigned operand is enough
                // (C converts the other); `>>` takes its signedness from the left side only.
                let (ca, cb) = if signed {
                    (au, bu && *op != ">>")
                } else if *op == ">>" {
                    (!au, false)
                } else {
                    (!au && !bu, false)
                };
                paren(p, format!("{} {} {}", side(a, ca, p), op, side(b, cb, p + 1)))
            }
            E::Not(a) => format!("!{}", a.render_prec(11, rcx)),
            E::Neg(a) => format!("-{}", a.render_prec(11, rcx)),
            E::Addr(abs) => match region_of(rcx, *abs) {
                Some((r, 0)) if r.word && r.len == 4 => format!("(int)&{}", r.name),
                Some((r, k)) if r.word && r.len == 4 => paren(9, format!("(int)&{} + {k}", r.name)),
                Some((r, 0)) => format!("(int){}", r.name),
                Some((r, k)) if r.word && k % 4 == 0 => format!("(int)&{}[{}]", r.name, k / 4),
                Some((r, k)) if !r.word => format!("(int)&{}[{k}]", r.name),
                Some((r, k)) => paren(9, format!("(int){} + {k}", r.name)),
                None => format!("{}", *abs as i32),
            },
            E::Load(t, a) => {
                if let E::Addr(abs) = **a {
                    if let Some((r, k)) = region_of(rcx, abs) {
                        if r.word && *t == "int" && k % 4 == 0 && k < r.len {
                            return if r.len == 4 { r.name.clone() } else { format!("{}[{}]", r.name, k / 4) };
                        }
                        if !r.word && (*t == "unsigned char" || *t == "char") && k < r.len {
                            return format!("{}[{k}]", r.name);
                        }
                    }
                }
                if let E::Const(v) = **a {
                    return format!("*({t} *){:#x}", v as u32);
                }
                format!("*({t} *)({})", a.render_prec(0, rcx))
            }
        }
    }
}

// ───────────────────────── frame addresses ─────────────────────────

/// An additive chain holding exactly one frame address: (the frame offset it was formed
/// from, the total byte offset, every other term).
fn frame_parts(e: &E) -> Option<(i32, i32, Vec<E>)> {
    fn walk(e: &E, frames: &mut Vec<i32>, k: &mut i32, rest: &mut Vec<E>) -> bool {
        match e {
            E::Frame(f) => {
                frames.push(*f);
                *k = k.wrapping_add(*f);
                true
            }
            E::Const(c) => {
                *k = k.wrapping_add(*c);
                true
            }
            E::Bin("+", a, b) => walk(a, frames, k, rest) && walk(b, frames, k, rest),
            E::Bin("-", a, b) if matches!(**b, E::Const(_)) => {
                if let E::Const(c) = **b {
                    *k = k.wrapping_sub(c);
                }
                walk(a, frames, k, rest)
            }
            _ if !e.has_bare_frame() => {
                rest.push(e.clone());
                true
            }
            _ => false,
        }
    }
    if !e.has_bare_frame() {
        return None;
    }
    let (mut frames, mut k, mut rest) = (Vec::new(), 0i32, Vec::new());
    (walk(e, &mut frames, &mut k, &mut rest) && frames.len() == 1).then(|| (frames[0], k, rest))
}

/// Flat frame mode: record every frame address used as a value (not as a load or store address).
fn collect_escapes(e: &E, out: &RefCell<Vec<Escape>>) {
    if !e.has_frame() {
        return;
    }
    if let E::Load(_, a) = e {
        match frame_parts(a) {
            Some((_, _, rest)) => rest.iter().for_each(|t| collect_escapes(t, out)),
            None => collect_escapes(a, out),
        }
        return;
    }
    match frame_parts(e) {
        Some((f, k, rest)) => {
            out.borrow_mut().push(Escape { f, k, dynamic: !rest.is_empty() });
            rest.iter().for_each(|t| collect_escapes(t, out));
        }
        None => e.kids().into_iter().for_each(|kid| collect_escapes(kid, out)),
    }
}

fn type_width(t: &str) -> i32 {
    match t {
        "int" => 4,
        "short" | "unsigned short" => 2,
        _ => 1,
    }
}

/// `x << 2`, `x * 4` → x for 4-byte elements (any term for bytes).
fn unscaled(d: &E, ew: i32) -> Option<E> {
    if ew == 1 {
        return Some(d.clone());
    }
    match d {
        E::Bin("<<", x, s) if **s == E::Const(ew.trailing_zeros() as i32) => Some((**x).clone()),
        E::Bin("*", x, c) | E::Bin("*", c, x) if **c == E::Const(ew) => Some((**x).clone()),
        _ => None,
    }
}

/// The element index of byte offset `rel` plus the scaled terms `rest` in array `o`.
fn index_of(rel: i32, rest: &[E], o: &frame::Obj) -> Option<E> {
    if !o.array || rel % o.ew != 0 {
        return None;
    }
    let mut idx: Option<E> = None;
    for d in rest {
        let x = unscaled(d, o.ew)?;
        idx = Some(match idx {
            None => x,
            Some(i) => E::bin("+", i, x),
        });
    }
    let c = E::Const(rel / o.ew);
    Some(match idx {
        None => c,
        Some(i) => E::bin("+", i, c),
    })
}

/// Split frame: a frame address as a value (`(int)&a[2]`, `(int)&x`, `(int)buf + 3`).
fn split_value(parts: &(i32, i32, Vec<E>), plan: &Plan, rcx: &Rcx) -> E {
    let (f, k, rest) = parts;
    let Some(o) = plan.pointing(frame::anchor(*f, *k)) else {
        rcx.split_fail.set(true);
        return E::Var(format!("(int)frame + {k}"));
    };
    let rel = k - o.start;
    if rel != 0 || !rest.is_empty() {
        if let Some(idx) = index_of(rel, rest, o) {
            if !rest.is_empty() || (0..=o.len / o.ew).contains(&(rel / o.ew)) {
                return E::Var(format!("(int)&{}[{}]", o.name, idx.render_prec(0, rcx)));
            }
        }
    }
    let mut e = E::bin("+", E::Var(o.base()), E::Const(rel));
    for d in rest {
        e = E::bin("+", e, d.clone());
    }
    e
}

/// Split frame: a load (or store target) of type `t` at a frame address.
fn split_load(t: &str, parts: &(i32, i32, Vec<E>), plan: &Plan, rcx: &Rcx) -> String {
    let (f, k, rest) = parts;
    let o = if rest.is_empty() { plan.holding(*k, type_width(t)) } else { plan.pointing(frame::anchor(*f, *k)) };
    if let Some(o) = o.filter(|o| o.same_type(t)) {
        let rel = k - o.start;
        if !o.array && rest.is_empty() && rel == 0 {
            return o.name.clone();
        }
        if let Some(idx) = index_of(rel, rest, o) {
            if !rest.is_empty() || (0..o.len / o.ew).contains(&(rel / o.ew)) {
                return format!("{}[{}]", o.name, idx.render_prec(0, rcx));
            }
        }
    }
    format!("*({t} *)({})", split_value(parts, plan, rcx).render_prec(0, rcx))
}

// ───────────────────────── program analysis ─────────────────────────

#[derive(Debug)]
struct Fail {
    line: usize,
    message: String,
}

fn fail<T>(ins: &AsmInstr, message: impl Into<String>) -> Result<T, Fail> {
    Err(Fail { line: ins.line, message: message.into() })
}

fn is_ret(i: &AsmInstr) -> bool {
    i.op == Op::Jalr && i.rd == 0 && i.rs1 == 1 && i.imm == 0
}
fn is_call(i: &AsmInstr) -> bool {
    i.op == Op::Jal && i.rd == 1
}
fn target(i: &AsmInstr) -> usize {
    ((i.addr as i64 + i.imm as i64) / 4) as usize
}
fn is_branch(op: Op) -> bool {
    matches!(op, Op::Beq | Op::Bne | Op::Blt | Op::Bge | Op::Bltu | Op::Bgeu)
}

const ARG_REGS: [u8; 8] = [10, 11, 12, 13, 14, 15, 16, 17];
const CLOBBERED: [u8; 15] = [5, 6, 7, 28, 29, 30, 31, 10, 11, 12, 13, 14, 15, 16, 17];

fn is_saved_reg(r: u8) -> bool {
    r == 8 || r == 9 || (18..=27).contains(&r)
}

#[derive(Debug, Clone, Default)]
struct Summary {
    params: usize,
    returns: bool,
}

struct Func {
    start: usize,
    name: String,
    /// reachable instruction indices
    body: BTreeSet<usize>,
    /// block start -> last instruction index (inclusive)
    blocks: BTreeMap<usize, usize>,
    is_entry: bool,
    /// first problem found while exploring (computed jump, etc.)
    problem: Option<Fail>,
    /// prologue stores of callee-saved registers (before the function writes them)
    saves: HashSet<usize>,
}

/// Marks a `Fence` that stands for a printing `ecall`; the low bits hold
/// its number. (A fence does nothing here, and both go on with the next
/// instruction.)
const PRINT_MARK: i32 = 0x5052_0000;

/// `Outputs::Registers`: every register the end of the program reads.
fn observed_at_end() -> Option<Vec<u8>> {
    RCX.with(|c| {
        let c = c.borrow();
        let mut regs = c.observed.clone()?;
        if c.prints {
            regs.push(10);
        }
        Some(regs)
    })
}

fn print_number(ins: &AsmInstr) -> Option<u64> {
    (ins.op == Op::Fence && ins.imm & !0xff == PRINT_MARK).then(|| (ins.imm & 0xff) as u64)
}

/// Finds out for every `ecall` before `end` whether it prints or ends the
/// program, and marks the ones that print. That takes a certain number in
/// `a7`; without one the program is refused.
fn mark_prints(prog: &mut Program, entry: usize, end: usize) -> Result<bool, LiftError> {
    let writes = |i: &AsmInstr| i.rd == 17 && !is_branch(i.op) && !matches!(i.op, Op::Sb | Op::Sh | Op::Sw);
    if !prog.instrs.iter().any(writes) {
        return Ok(false);
    }
    // For each instruction: not reached yet, or what a7 holds before it.
    let mut before: Vec<Option<Option<i32>>> = vec![None; prog.instrs.len()];
    let mut work = vec![(entry, Some(0))];
    while let Some((i, number)) = work.pop() {
        if i >= prog.instrs.len() {
            continue;
        }
        let joined = match before[i] {
            None => number,
            Some(old) if old == number => continue,
            Some(None) => continue,
            Some(_) => None,
        };
        before[i] = Some(joined);
        let ins = &prog.instrs[i];
        let after = match ins.op {
            Op::Addi if ins.rd == 17 && ins.rs1 == 0 => Some(ins.imm),
            Op::Addi if ins.rd == 17 && ins.rs1 == 17 => joined.map(|n| n.wrapping_add(ins.imm)),
            _ if writes(ins) => None,
            _ => joined,
        };
        if is_branch(ins.op) {
            work.push((target(ins), after));
            work.push((i + 1, after));
        } else if ins.op == Op::Jal {
            work.push((target(ins), after));
            if ins.rd != 0 {
                work.push((i + 1, None));
            }
        } else if ins.op == Op::Ecall {
            if joined.map_or(true, |n| crate::print::prints(n as u32 as u64)) {
                work.push((i + 1, after));
            }
        } else if !matches!(ins.op, Op::Jalr | Op::Ebreak) {
            work.push((i + 1, after));
        }
    }
    let mut any = false;
    for (i, ins) in prog.instrs.iter_mut().enumerate().take(end) {
        if ins.op != Op::Ecall {
            continue;
        }
        match before[i] {
            Some(Some(number)) if crate::print::prints(number as u32 as u64) => {
                ins.op = Op::Fence;
                ins.imm = PRINT_MARK | number;
                any = true;
            }
            Some(None) => {
                return Err(LiftError {
                    line: ins.line,
                    message: "an ecall prints or ends the program depending on a7, and the number in a7 is not certain here; set it right before, as in li a7, 1".into(),
                })
            }
            _ => {}
        }
    }
    Ok(any)
}

fn explore(prog: &Program, start: usize, callees: &mut BTreeSet<usize>) -> (BTreeSet<usize>, BTreeMap<usize, usize>, Option<Fail>) {
    let n = prog.instrs.len();
    let mut body = BTreeSet::new();
    let mut leaders = BTreeSet::new();
    let mut work = vec![start];
    let mut problem = None;
    leaders.insert(start);
    while let Some(i) = work.pop() {
        if i >= n {
            if problem.is_none() {
                let last = &prog.instrs[n - 1];
                problem = Some(Fail { line: last.line, message: "control runs past the last instruction".into() });
            }
            continue;
        }
        if !body.insert(i) {
            continue;
        }
        let ins = &prog.instrs[i];
        if is_branch(ins.op) {
            let t = target(ins);
            leaders.insert(t);
            leaders.insert(i + 1);
            work.push(t);
            work.push(i + 1);
        } else if ins.op == Op::Jal && ins.rd == 0 {
            let t = target(ins);
            leaders.insert(t);
            leaders.insert(i + 1);
            work.push(t);
        } else if is_call(ins) {
            callees.insert(target(ins));
            work.push(i + 1);
        } else if ins.op == Op::Jal || ins.op == Op::Jalr {
            if is_ret(ins) {
                leaders.insert(i + 1);
            } else if problem.is_none() {
                problem = Some(Fail { line: ins.line, message: format!("computed jump `{}` cannot be structured", ins.text.trim()) });
            }
        } else if matches!(ins.op, Op::Ecall | Op::Ebreak) {
            leaders.insert(i + 1);
        } else {
            work.push(i + 1);
        }
    }
    let mut blocks = BTreeMap::new();
    let mut cur: Option<usize> = None;
    let mut prev: Option<usize> = None;
    for &i in &body {
        let new_block = leaders.contains(&i) || prev.map_or(true, |p| p + 1 != i);
        if new_block {
            if let (Some(s), Some(p)) = (cur, prev) {
                blocks.insert(s, p);
            }
            cur = Some(i);
        }
        prev = Some(i);
    }
    if let (Some(s), Some(p)) = (cur, prev) {
        blocks.insert(s, p);
    }
    (body, blocks, problem)
}

/// Register uses and defs of one instruction (x0 and sp excluded; ra handled separately).
fn use_def_at(ins: &AsmInstr, sums: &HashMap<usize, Summary>, returns: bool, is_entry: bool, save: bool) -> (Vec<u8>, Vec<u8>) {
    if save {
        return (Vec::new(), Vec::new());
    }
    let r = |x: u8| if x == 0 || x == 2 || x == 1 { None } else { Some(x) };
    let mut u = Vec::new();
    let mut d = Vec::new();
    use Op::*;
    match ins.op {
        Lui | Auipc => d.extend(r(ins.rd)),
        Jal if ins.rd == 1 => {
            let s = sums.get(&target(ins)).cloned().unwrap_or_default();
            u.extend(ARG_REGS[..s.params].iter().copied());
            d.extend(CLOBBERED.iter().copied());
        }
        Jal => {}
        Jalr => {
            let observed = if is_entry && is_ret(ins) { observed_at_end() } else { None };
            if let Some(regs) = observed {
                u.extend(regs);
            } else if is_ret(ins) && returns {
                u.push(10);
            }
        }
        Beq | Bne | Blt | Bge | Bltu | Bgeu | Sb | Sh | Sw => {
            u.extend(r(ins.rs1));
            u.extend(r(ins.rs2));
        }
        Lb | Lh | Lw | Lbu | Lhu | Addi | Slti | Sltiu | Xori | Ori | Andi | Slli | Srli | Srai => {
            u.extend(r(ins.rs1));
            d.extend(r(ins.rd));
        }
        Ecall | Ebreak => {
            if is_entry {
                match observed_at_end() {
                    Some(regs) => u.extend(regs),
                    None => u.push(10),
                }
            }
        }
        Fence if print_number(ins).is_some() => u.push(10),
        Fence => {}
        _ => {
            u.extend(r(ins.rs1));
            u.extend(r(ins.rs2));
            d.extend(r(ins.rd));
        }
    }
    (u, d)
}

fn liveness(prog: &Program, f: &Func, sums: &HashMap<usize, Summary>, returns: bool) -> HashMap<usize, BTreeSet<u8>> {
    let succ = |b: usize| -> Vec<usize> {
        let end = f.blocks[&b];
        let ins = &prog.instrs[end];
        let mut s = Vec::new();
        if is_branch(ins.op) {
            s.push(target(ins));
            s.push(end + 1);
        } else if ins.op == Op::Jal && ins.rd == 0 {
            s.push(target(ins));
        } else if is_ret(ins) || matches!(ins.op, Op::Ecall | Op::Ebreak | Op::Jalr) {
        } else {
            s.push(end + 1);
        }
        s.into_iter().filter(|x| f.blocks.contains_key(x)).collect()
    };
    let mut live_in: HashMap<usize, BTreeSet<u8>> = f.blocks.keys().map(|&b| (b, BTreeSet::new())).collect();
    let mut live_out: HashMap<usize, BTreeSet<u8>> = live_in.clone();
    loop {
        let mut changed = false;
        for (&b, &end) in f.blocks.iter().rev() {
            let mut out = BTreeSet::new();
            for s in succ(b) {
                out.extend(live_in[&s].iter().copied());
            }
            let mut live = out.clone();
            for i in (b..=end).rev() {
                let (u, d) = use_def_at(&prog.instrs[i], sums, returns, f.is_entry, f.saves.contains(&i));
                for x in d {
                    live.remove(&x);
                }
                live.extend(u);
            }
            if live != live_in[&b] || out != live_out[&b] {
                changed = true;
                live_in.insert(b, live);
                live_out.insert(b, out);
            }
        }
        if !changed {
            break;
        }
    }
    let mut res = live_out;
    res.insert(usize::MAX, live_in[&f.start].clone());
    res
}

// ───────────────────────── per-function lifting ─────────────────────────

const C_KEYWORDS: &[&str] = &[
    "auto", "break", "case", "char", "const", "continue", "default", "do", "else", "enum", "extern", "for", "goto", "if",
    "int", "long", "register", "return", "short", "signed", "sizeof", "static", "struct", "switch", "typedef", "union",
    "unsigned", "void", "volatile", "while", "main", "double", "float", "inline", "restrict", "bool", "true", "false",
    "_Bool", "NULL", "asm", "typeof", "alignof", "class", "new", "delete", "this",
];

fn ident(s: &str) -> Option<String> {
    let s = s.trim();
    let ok = !s.is_empty()
        && s.chars().next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        && !C_KEYWORDS.contains(&s);
    ok.then(|| s.to_string())
}

/// Deepest if/loop nesting the lifter structures; deeper functions stay assembly.
const MAX_LIFT_DEPTH: usize = 32;

enum Exit {
    Block(usize),
    Done,
}

struct Line {
    depth: usize,
    text: String,
    asm: Vec<u32>,
}

struct Cx<'a> {
    prog: &'a Program,
    src: &'a [&'a str],
    f: &'a Func,
    sums: &'a HashMap<usize, Summary>,
    names: &'a HashMap<usize, String>,
    returns: bool,
    live_out: HashMap<usize, BTreeSet<u8>>,
    state: HashMap<u8, E>,
    /// sp offset relative to entry, per block start
    sp_at: HashMap<usize, i32>,
    sp: i32,
    slot_names: HashMap<i32, String>,
    save_slots: HashMap<i32, u8>,
    ra_ok: bool,
    lines: Vec<Line>,
    pending_asm: Vec<u32>,
    last_line: u32,
    bad_addr: Option<u32>,
    /// frame mode: size in bytes of the frame array
    frame: Option<i32>,
    /// frame mode, split: the objects and the slots that are plain locals
    plan: Option<Plan>,
    /// frame mode: every load and store at a frame address (for `frame::plan`)
    accs: Vec<Access>,
    /// frame mode: comments on `addi rd, sp, k` by frame offset (`&s[0]`)
    base_hints: HashMap<i32, String>,
    declared: HashSet<String>,
    seen: HashSet<String>,
    predeclare: BTreeSet<String>,
    reg_locals: BTreeSet<String>,
    params: Vec<String>,
    param_rename: HashMap<u8, String>,
    tmp: usize,
    loops: Vec<(usize, usize)>,
    used_names: HashSet<String>,
    /// Live registers after each instruction of a block, computed once per block
    /// (Run U2: recomputing per call was quadratic in the block length).
    live_cache: RefCell<HashMap<usize, Vec<BTreeSet<u8>>>>,
    /// `Outputs::Registers` in the entry function: the registers it writes, all results.
    observed: Option<Vec<u8>>,
    /// Registers the entry function reads before writing: declared `= 0` (the simulator's start).
    zero_inits: Vec<String>,
}

impl<'a> Cx<'a> {
    fn ins(&self, i: usize) -> &'a AsmInstr {
        &self.prog.instrs[i]
    }

    fn reg_name(r: u8) -> String {
        abi_name(r).to_string()
    }

    fn read(&self, r: u8, ins: &AsmInstr) -> Result<E, Fail> {
        if r == 0 {
            return Ok(E::Const(0));
        }
        if r == 2 {
            if let Some(n) = self.frame {
                return Ok(Self::frame_addr(self.sp, n));
            }
            return fail(ins, "uses the stack pointer as a value (address of a local)");
        }
        if r == 1 {
            return fail(ins, "uses ra as a value");
        }
        let e = self.state.get(&r).cloned().unwrap_or_else(|| E::Var(Self::reg_name(r)));
        if e.has_poison() {
            return fail(ins, format!("reads {} after it was clobbered", abi_name(r)));
        }
        Ok(e)
    }

    /// Split frame: the slot at sp offset `key` is a plain local.
    fn is_free(&self, key: i32) -> bool {
        self.plan.as_ref().is_some_and(|p| p.free.contains(&key.wrapping_add(self.frame.unwrap_or(0))))
    }

    /// The instruction's comment when it is one token (`x`, `a[0]`, `&s[0]`): the C translator's annotations.
    fn hint(&self, ins: &AsmInstr) -> Option<String> {
        let line = self.src.get(ins.line.wrapping_sub(1))?;
        let mut words = line.split_once('#')?.1.split_whitespace();
        let w = words.next()?;
        words.next().is_none().then(|| w.to_string())
    }

    fn note_access(&mut self, addr: &E, ty: &'static str, load: bool, direct: bool, ins: &AsmInstr) {
        if self.frame.is_none() {
            return;
        }
        if let Some((f, k, rest)) = frame_parts(addr) {
            let hint = self.hint(ins);
            self.accs.push(Access { f, k, dynamic: !rest.is_empty(), width: type_width(ty), ty, load, direct, hint });
        }
    }

    fn note(&mut self, line: u32) {
        self.pending_asm.push(line);
        self.last_line = line;
    }

    /// Registers not live after instruction `i` can never be read again: forget them before a side effect.
    fn drop_dead(&mut self, b: usize, i: usize) {
        let live = self.live_after(b, i);
        let regs: Vec<u8> = self.state.keys().copied().filter(|r| !live.contains(r)).collect();
        for r in regs {
            self.state.insert(r, E::Poison);
        }
    }

    fn emit(&mut self, depth: usize, text: String, extra: &[u32]) {
        let mut asm = std::mem::take(&mut self.pending_asm);
        asm.extend_from_slice(extra);
        if asm.is_empty() {
            asm.push(if self.last_line == 0 { self.prog.instrs[self.f.start].line as u32 } else { self.last_line });
        }
        asm.sort_unstable();
        asm.dedup();
        for w in text.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_')) {
            if !w.is_empty() {
                self.seen.insert(w.to_string());
            }
        }
        self.lines.push(Line { depth, text, asm });
    }

    fn fresh_tmp(&mut self) -> String {
        loop {
            self.tmp += 1;
            let n = format!("tmp{}", self.tmp);
            if !self.used_names.contains(&n) {
                self.used_names.insert(n.clone());
                return n;
            }
        }
    }

    /// Before `name` changes, spill every pending register value that still reads it.
    fn spill_readers(&mut self, depth: usize, pred: &dyn Fn(&E) -> bool) {
        let regs: Vec<u8> = self.state.iter().filter(|(_, e)| !e.has_poison() && pred(e)).map(|(r, _)| *r).collect();
        for r in regs {
            let e = self.state[&r].clone();
            let t = self.fresh_tmp();
            self.declared.insert(t.clone());
            if !e.addrs_ok() && self.bad_addr.is_none() {
                self.bad_addr = Some(self.last_line);
            }
            self.emit(depth, format!("{} {t} = {};", Self::ty(&t), e.render()), &[]);
            self.state.insert(r, E::Var(t));
        }
    }

    fn check(&self, e: &E, ins: &AsmInstr) -> Result<(), Fail> {
        if e.addrs_ok() {
            Ok(())
        } else {
            fail(ins, "uses an address outside the data segment (code addresses move when compiled back)")
        }
    }

    /// Effective address of a load or store; a constant inside the data segment is a data address.
    fn address(&self, ins: &AsmInstr, imm: E) -> Result<E, Fail> {
        let mut a = E::bin("+", self.read(ins.rs1, ins)?, imm);
        if let E::Const(v) = a {
            if addr_in_data(v as u32) {
                a = E::Addr(v as u32);
            } else if addr_free(v as u32) {
                // past the program's data image: untouched by globals in both programs, so the
                // same absolute address means the same memory after the round trip
            } else {
                return fail(ins, "accesses a constant address outside the data segment");
            }
        }
        self.check(&a, ins)?;
        Ok(a)
    }

    fn ty(name: &str) -> &'static str {
        if is_unsigned_local(name) {
            "unsigned"
        } else {
            "int"
        }
    }

    fn assign(&mut self, depth: usize, name: String, e: E) {
        if !e.addrs_ok() && self.bad_addr.is_none() {
            self.bad_addr = Some(self.last_line);
        }
        let n2 = name.clone();
        self.spill_readers(depth, &move |x: &E| x.uses(&n2));
        let used_before = self.seen.contains(&name);
        if !self.declared.contains(&name) && depth == 1 && !used_before && !self.reg_locals.contains(&name) {
            self.declared.insert(name.clone());
            self.emit(depth, format!("{} {name} = {};", Self::ty(&name), e.render()), &[]);
        } else {
            if !self.declared.contains(&name) {
                self.predeclare.insert(name.clone());
            }
            let text = match &e {
                E::Bin(op, a, rhs) if matches!(*op, "+" | "-" | "*" | "&" | "|" | "^" | "<<") && **a == E::Var(name.clone()) => {
                    format!("{name} {op}= {};", rhs.render())
                }
                _ => format!("{name} = {};", e.render()),
            };
            self.emit(depth, text, &[]);
        }
    }

    fn slot_name(&mut self, key: i32) -> String {
        if let Some(n) = self.slot_names.get(&key) {
            return n.clone();
        }
        let mut k = self.slot_names.len();
        let n = loop {
            let n = format!("v{k}");
            if !self.used_names.contains(&n) {
                break n;
            }
            k += 1;
        };
        self.used_names.insert(n.clone());
        self.slot_names.insert(key, n.clone());
        n
    }

    fn comment_name(&self, ins: &AsmInstr) -> Option<String> {
        let line = self.src.get(ins.line.wrapping_sub(1))?;
        let c = line.split_once('#')?.1;
        ident(c.trim().split_whitespace().next()?)
    }

    /// Live registers after instruction `i` within its block.
    fn live_after(&self, b: usize, i: usize) -> BTreeSet<u8> {
        let end = self.f.blocks[&b];
        let step = |live: &mut BTreeSet<u8>, j: usize| {
            let (u, d) = use_def_at(self.ins(j), self.sums, self.returns, self.f.is_entry, self.f.saves.contains(&j));
            for x in d {
                live.remove(&x);
            }
            live.extend(u);
        };
        if i < b || i > end {
            let mut live = self.live_out[&b].clone();
            for j in ((i + 1)..=end).rev() {
                step(&mut live, j);
            }
            return live;
        }
        let mut cache = self.live_cache.borrow_mut();
        let after = cache.entry(b).or_insert_with(|| {
            // after[k]: live after instruction b + k, walking back from the block's live-out set
            let mut after = vec![BTreeSet::new(); end + 1 - b];
            let mut live = self.live_out[&b].clone();
            for j in (b..=end).rev() {
                after[j - b] = live.clone();
                step(&mut live, j);
            }
            after
        });
        after[i - b].clone()
    }

    fn reset_state(&mut self, b: usize) {
        self.state.clear();
        self.sp = self.sp_at.get(&b).copied().unwrap_or(0);
    }

    /// Symbolically execute instructions b..=last (the block body, no terminator), emitting side effects.
    fn run_block(&mut self, b: usize, last_body: Option<usize>, depth: usize) -> Result<(), Fail> {
        let Some(last) = last_body else { return Ok(()) };
        for i in b..=last {
            self.step(b, i, depth)?;
        }
        Ok(())
    }

    /// What a0 holds before instruction `i`, when the instructions of its
    /// block alone say so: `la t0, msg` and `mv a0, t0`, for one.
    fn text_address(&self, b: usize, i: usize) -> Option<u32> {
        let mut known: HashMap<u8, u32> = HashMap::new();
        for j in b..i {
            let ins = self.ins(j);
            let value = match ins.op {
                Op::Lui => Some((ins.imm as u32).wrapping_shl(12)),
                Op::Addi if ins.rs1 == 0 => Some(ins.imm as u32),
                Op::Addi => known.get(&ins.rs1).map(|v| v.wrapping_add(ins.imm as u32)),
                // A call may change any register.
                Op::Jal | Op::Jalr => {
                    known.clear();
                    None
                }
                _ if is_branch(ins.op) || matches!(ins.op, Op::Sb | Op::Sh | Op::Sw) || print_number(ins).is_some() => continue,
                _ => None,
            };
            match value {
                Some(v) => known.insert(ins.rd, v),
                None => known.remove(&ins.rd),
            };
        }
        known.get(&10).copied()
    }

    /// The C for an `ecall` that prints `v`.
    fn printed(&self, number: u64, v: &E, ins: &AsmInstr) -> Result<String, Fail> {
        use crate::print::{PRINT_CHAR, PRINT_HEX, PRINT_INT, PRINT_UNSIGNED};
        Ok(match (number, v) {
            (PRINT_INT, _) => format!("printf(\"%d\", {});", v.render()),
            (PRINT_HEX, _) => format!("printf(\"%x\", {});", v.render()),
            (PRINT_UNSIGNED, _) => format!("printf(\"%u\", {});", v.render()),
            (PRINT_CHAR, E::Const(10)) => "putchar('\\n');".into(),
            (PRINT_CHAR, E::Const(c @ 32..=126)) if !matches!(c, 39 | 92) => format!("putchar('{}');", *c as u8 as char),
            (PRINT_CHAR, _) => format!("putchar({});", v.render()),
            _ => {
                let at = match v {
                    E::Addr(at) => *at,
                    E::Const(at) => *at as u32,
                    _ => return fail(ins, "prints text from an address that is not certain"),
                };
                let start = at.wrapping_sub(crate::DATA_BASE) as usize;
                let bytes = self.prog.data.get(start..).unwrap_or(&[]);
                let Some(end) = bytes.iter().take(crate::limits::MAX_PRINTED_TEXT_BYTES).position(|b| *b == 0) else {
                    return fail(ins, "prints text that has no zero byte at its end");
                };
                // Only stores to the stack: the text is still what it was.
                let fixed = self.prog.instrs.iter().all(|i| !matches!(i.op, Op::Sb | Op::Sh | Op::Sw) || i.rs1 == 2);
                if fixed {
                    crate::translate::printf_text(&bytes[..end])
                } else {
                    let region = RCX.with(|c| region_of(&c.borrow(), at).map(|(r, offset)| (r.name.clone(), offset)));
                    match region {
                        Some((name, 0)) => format!("printf(\"%s\", (char *){name});"),
                        _ => return fail(ins, "prints text from the middle of a piece of data that may have changed"),
                    }
                }
            }
        })
    }

    fn step(&mut self, b: usize, i: usize, depth: usize) -> Result<(), Fail> {
        let ins = self.ins(i);
        self.note(ins.line as u32);
        use Op::*;
        let imm = E::Const(ins.imm);
        let rd = ins.rd;
        // sp arithmetic: frames disappear
        if rd == 2 {
            if ins.op == Addi && ins.rs1 == 2 {
                self.sp = self.sp.wrapping_add(ins.imm);
                return Ok(());
            }
            return fail(ins, "writes sp other than by addi sp, sp, k");
        }
        let val: Option<E> = match ins.op {
            Lui => Some(E::Const((ins.imm as u32).wrapping_shl(12) as i32)),
            Auipc => Some(E::Addr(ins.addr.wrapping_add((ins.imm as u32) << 12))),
            Addi if ins.rs1 == 2 && self.frame.is_some() => {
                let key = self.sp.wrapping_add(ins.imm);
                if let Some(h) = self.hint(ins) {
                    self.base_hints.insert(key.wrapping_add(self.frame.unwrap()), h);
                }
                Some(Self::frame_addr(key, self.frame.unwrap()))
            }
            Addi if ins.rs1 == 2 => return fail(ins, "takes the address of a stack slot"),
            Addi => Some(E::bin("+", self.read(ins.rs1, ins)?, imm)),
            Xori => Some(E::bin("^", self.read(ins.rs1, ins)?, imm)),
            Ori => Some(E::bin("|", self.read(ins.rs1, ins)?, imm)),
            Andi => Some(E::bin("&", self.read(ins.rs1, ins)?, imm)),
            Slli => Some(E::bin("<<", self.read(ins.rs1, ins)?, imm)),
            Srai => Some(E::s(">>", self.read(ins.rs1, ins)?, imm)),
            Srli => Some(E::u(">>", self.read(ins.rs1, ins)?, imm)),
            Slti => Some(E::s("<", self.read(ins.rs1, ins)?, imm)),
            Sltiu if ins.imm == 1 => Some(E::compare_zero("==", self.read(ins.rs1, ins)?)),
            Sltiu => Some(E::u("<", self.read(ins.rs1, ins)?, imm)),
            Add | Sub | Mul | Div | Rem | And | Or | Xor | Sll | Sra | Slt => {
                let a = self.read(ins.rs1, ins)?;
                let c = self.read(ins.rs2, ins)?;
                let op = match ins.op {
                    Add => "+",
                    Sub => "-",
                    Mul => "*",
                    Div => "/",
                    Rem => "%",
                    And => "&",
                    Or => "|",
                    Xor => "^",
                    Sll => "<<",
                    Sra => ">>",
                    _ => "<",
                };
                if ins.op == Sub && ins.rs1 == 0 {
                    Some(E::Neg(Box::new(c)))
                } else if matches!(ins.op, Div | Rem | Sra | Slt) {
                    Some(E::s(op, a, c))
                } else {
                    Some(E::bin(op, a, c))
                }
            }
            Sltu if ins.rs1 == 0 => Some(E::compare_zero("!=", self.read(ins.rs2, ins)?)),
            Sltu => Some(E::u("<", self.read(ins.rs1, ins)?, self.read(ins.rs2, ins)?)),
            Srl => Some(E::u(">>", self.read(ins.rs1, ins)?, self.read(ins.rs2, ins)?)),
            Divu | Remu => {
                let op = if ins.op == Divu { "/" } else { "%" };
                Some(E::u(op, self.read(ins.rs1, ins)?, self.read(ins.rs2, ins)?))
            }
            Mulh | Mulhsu | Mulhu => return fail(ins, "high-half multiply has no C equivalent in the subset"),
            Lb | Lh | Lw | Lbu | Lhu => {
                let frame_key = self.sp.wrapping_add(ins.imm);
                if ins.rs1 == 2 && self.frame.is_some() && !(ins.op == Lw && self.save_slots.contains_key(&frame_key)) && !self.is_free(frame_key) {
                    let ty = match ins.op {
                        Lb => "signed char",
                        Lh => "short",
                        Lw => "int",
                        Lbu => "unsigned char",
                        _ => "unsigned short",
                    };
                    let addr = Self::frame_addr(frame_key, self.frame.unwrap());
                    self.note_access(&addr, ty, true, true, ins);
                    Some(E::Load(ty, Box::new(addr)))
                } else if ins.rs1 == 2 {
                    if ins.op != Lw {
                        return fail(ins, "partial-width access to a stack slot");
                    }
                    let key = self.sp.wrapping_add(ins.imm);
                    if let Some(&saved) = self.save_slots.get(&key) {
                        if saved != rd {
                            return fail(ins, "reads a register save slot into another register");
                        }
                        if rd == 1 {
                            self.ra_ok = true;
                        } else {
                            self.state.insert(rd, E::Poison);
                        }
                        return Ok(());
                    }
                    if rd == 1 {
                        return fail(ins, "loads ra from a slot that does not hold it");
                    }
                    if !self.slot_names.contains_key(&key) {
                        if let Some(n) = self.comment_name(ins).filter(|n| !self.used_names.contains(n)) {
                            self.used_names.insert(n.clone());
                            self.slot_names.insert(key, n);
                        }
                    }
                    Some(E::Var(self.slot_name(key)))
                } else {
                    let ty = match ins.op {
                        Lb => "signed char",
                        Lh => "short",
                        Lw => "int",
                        Lbu => "unsigned char",
                        _ => "unsigned short",
                    };
                    let addr = self.address(ins, imm)?;
                    self.note_access(&addr, ty, true, false, ins);
                    Some(E::Load(ty, Box::new(addr)))
                }
            }
            Sb | Sh | Sw => {
                if ins.rs1 == 2 {
                    if ins.op != Sw && self.frame.is_none() {
                        return fail(ins, "partial-width access to a stack slot");
                    }
                    let key = self.sp.wrapping_add(ins.imm);
                    let r = ins.rs2;
                    if r == 1 || self.f.saves.contains(&i) {
                        if r == 1 && !self.ra_ok {
                            return fail(ins, "saves ra after a call clobbered it");
                        }
                        if self.slot_names.contains_key(&key) {
                            return fail(ins, "register save slot is also used as a variable");
                        }
                        self.save_slots.insert(key, r);
                        return Ok(());
                    }
                    if let Some(n) = self.frame.filter(|_| !self.is_free(key)) {
                        if self.save_slots.contains_key(&key) {
                            return fail(ins, "overwrites a register save slot");
                        }
                        let addr = Self::frame_addr(key, n);
                        let v = self.read(r, ins)?;
                        self.check(&v, ins)?;
                        self.drop_dead(b, i);
                        self.spill_readers(depth, &|e: &E| e.has_load());
                        let ty = match ins.op {
                            Sb => "char",
                            Sh => "short",
                            _ => "int",
                        };
                        self.note_access(&addr, ty, false, true, ins);
                        self.emit_store(depth, ty, addr, &v);
                        return Ok(());
                    }
                    if self.save_slots.contains_key(&key) {
                        return fail(ins, "overwrites a register save slot");
                    }
                    // parameter spilled by the prologue: name the parameter after the slot
                    let v = self.read(r, ins)?;
                    self.check(&v, ins)?;
                    let fresh_slot = !self.slot_names.contains_key(&key);
                    if fresh_slot {
                        if let Some(n) = self.comment_name(ins).filter(|n| !self.used_names.contains(n)) {
                            self.used_names.insert(n.clone());
                            self.slot_names.insert(key, n);
                        }
                    }
                    let name = self.slot_name(key);
                    if fresh_slot && b == self.f.start && ARG_REGS.contains(&r) && v == E::Var(Self::reg_name(r)) && self.params.contains(&Self::reg_name(r)) && !self.live_after(b, i).contains(&r) && !self.param_rename.contains_key(&r) {
                        self.param_rename.insert(r, name.clone());
                        self.declared.insert(name.clone());
                        return Ok(());
                    }
                    self.drop_dead(b, i);
                    self.assign(depth, name, v);
                    return Ok(());
                }
                let ty = match ins.op {
                    Sb => "char",
                    Sh => "short",
                    _ => "int",
                };
                let addr = self.address(ins, imm)?;
                let v = self.read(ins.rs2, ins)?;
                self.check(&v, ins)?;
                self.drop_dead(b, i);
                self.spill_readers(depth, &|e: &E| e.has_load());
                self.note_access(&addr, ty, false, false, ins);
                self.emit_store(depth, ty, addr, &v);
                return Ok(());
            }
            Jal if rd == 1 => {
                let t = target(ins);
                let s = self.sums.get(&t).cloned().unwrap_or_default();
                let mut args = Vec::new();
                for &a in &ARG_REGS[..s.params] {
                    let v = self.read(a, ins)?;
                    self.check(&v, ins)?;
                    args.push(v.render());
                }
                self.drop_dead(b, i);
                self.spill_readers(depth, &|e: &E| e.has_load());
                let call = format!("{}({})", self.names[&t], args.join(", "));
                if !self.ra_ok && !self.save_slots.values().any(|&r| r == 1) && !self.f.is_entry {
                    return fail(ins, "calls without saving ra");
                }
                self.ra_ok = false;
                for r in CLOBBERED {
                    self.state.insert(r, E::Poison);
                }
                if s.returns && self.live_after(b, i).contains(&10) {
                    let t = self.fresh_tmp();
                    self.declared.insert(t.clone());
                    self.emit(depth, format!("int {t} = {call};"), &[]);
                    self.state.insert(10, E::Var(t));
                } else {
                    self.emit(depth, format!("{call};"), &[]);
                }
                return Ok(());
            }
            Fence => {
                let Some(number) = print_number(ins) else { return Ok(()) };
                let v = self.read(10, ins)?;
                self.check(&v, ins)?;
                let v = match self.text_address(b, i) {
                    Some(at) if number == crate::print::PRINT_TEXT => E::Addr(at),
                    _ => v,
                };
                let text = self.printed(number, &v, ins)?;
                self.emit(depth, text, &[]);
                return Ok(());
            }
            _ => return fail(ins, format!("`{}` is not lifted", ins.text.trim())),
        };
        if rd == 1 {
            return fail(ins, "writes ra");
        }
        if rd != 0 {
            if let Some(v) = val {
                if self.observed.as_ref().is_some_and(|o| o.contains(&rd)) {
                    // Every register is a visible result: keep each write, under the register's name.
                    let name = Self::reg_name(rd);
                    self.state.remove(&rd);
                    self.assign(depth, name.clone(), v);
                    self.state.insert(rd, E::Var(name));
                } else {
                    self.state.insert(rd, v);
                }
            }
        }
        // drop dead values so they never force spills
        let live = self.live_after(b, i);
        let dead: Vec<u8> = self.state.keys().copied().filter(|r| !live.contains(r)).collect();
        for r in dead {
            self.state.remove(&r);
            self.state.insert(r, E::Poison);
        }
        Ok(())
    }

    /// Assign every live-out register whose value is still a pending expression.
    fn materialize(&mut self, b: usize, depth: usize, keep: &[u8]) {
        let live = self.live_out[&b].clone();
        let regs: Vec<u8> = self.state.keys().copied().collect();
        for r in regs {
            if !live.contains(&r) && !keep.contains(&r) {
                self.state.insert(r, E::Poison);
            }
        }
        let mut todo: Vec<(u8, String, E)> = Vec::new();
        for r in live {
            let name = self.local_of(r);
            let e = self.state.get(&r).cloned().unwrap_or(E::Var(name.clone()));
            if e == E::Var(name.clone()) || e.has_poison() {
                continue;
            }
            todo.push((r, name, e));
        }
        // Assign in an order where no value still waiting to be assigned reads an already assigned name.
        while !todo.is_empty() {
            let pick = (0..todo.len())
                .find(|&k| {
                    let n = &todo[k].1;
                    !self.state.iter().any(|(r, e)| *r != todo[k].0 && !e.has_poison() && e.uses(n))
                })
                .unwrap_or(0);
            let (r, name, e) = todo.remove(pick);
            self.reg_locals.insert(name.clone());
            self.state.remove(&r);
            self.assign(depth, name.clone(), e);
            self.state.insert(r, E::Var(name.clone()));
            for t in todo.iter_mut() {
                if let Some(cur) = self.state.get(&t.0) {
                    t.2 = cur.clone();
                }
            }
        }
    }

    /// Frame mode: sp offset `key` (relative to entry) is byte `key + n` of the frame.
    fn frame_addr(key: i32, n: i32) -> E {
        E::Frame(key + n)
    }

    /// `*p = v;`, or `*p op= x;` when v is `*p op x` (same place, same type).
    fn emit_store(&mut self, depth: usize, ty: &'static str, addr: E, v: &E) {
        let lhs = E::Load(ty, Box::new(addr)).render();
        if let E::Bin(op, a, rhs) = v {
            if matches!(*op, "+" | "-" | "*" | "&" | "|" | "^" | "<<") && matches!(&**a, E::Load(t, _) if type_width(t) == type_width(ty)) && a.render() == lhs {
                self.emit(depth, format!("{lhs} {op}= {};", rhs.render()), &[]);
                return;
            }
        }
        self.emit(depth, format!("{lhs} = {};", v.render()), &[]);
    }

    fn local_of(&self, r: u8) -> String {
        self.param_rename.get(&r).cloned().unwrap_or_else(|| Self::reg_name(r))
    }

    fn cond(&self, ins: &AsmInstr) -> Result<E, Fail> {
        let a = self.read(ins.rs1, ins)?;
        let b = self.read(ins.rs2, ins)?;
        self.check(&a, ins)?;
        self.check(&b, ins)?;
        Ok(match ins.op {
            Op::Beq if ins.rs2 == 0 => E::compare_zero("==", a),
            Op::Bne if ins.rs2 == 0 => E::compare_zero("!=", a),
            Op::Beq => E::bin("==", a, b),
            Op::Bne => E::bin("!=", a, b),
            Op::Blt => E::s("<", a, b),
            Op::Bge => E::s(">=", a, b),
            Op::Bltu => E::u("<", a, b),
            _ => E::u(">=", a, b),
        })
    }

    /// `Outputs::Registers`: before the entry function ends, one comment naming the registers it leaves set.
    fn note_outputs(&mut self, depth: usize) {
        let Some(obs) = self.observed.clone() else { return };
        let set: Vec<&str> = obs.iter().filter(|r| self.state.get(r).map_or(true, |e| !e.has_poison())).map(|&r| abi_name(r)).collect();
        if !set.is_empty() {
            self.emit(depth, format!("/* registers left set: {} */", set.join(", ")), &[]);
        }
    }

    fn ret_value(&self, ins: &AsmInstr) -> Result<String, Fail> {
        if let Some(obs) = &self.observed {
            // A program that prints passes its values in a0, so a0 is not in the list.
            let written = obs.contains(&10) || self.f.body.iter().any(|&i| self.ins(i).rd == 10 && print_number(self.ins(i)).is_none());
            let a0 = written && self.state.get(&10).map_or(true, |e| !e.has_poison());
            return Ok(if a0 { format!("return {};", self.read(10, ins)?.render()) } else { "return 0;".into() });
        }
        if self.f.is_entry || self.returns {
            let v = self.read(10, ins)?;
            self.check(&v, ins)?;
            Ok(format!("return {};", v.render()))
        } else {
            Ok("return;".into())
        }
    }

    fn back_edge_source(&self, h: usize) -> Option<usize> {
        self.f
            .blocks
            .iter()
            .filter(|(&s, _)| s >= h)
            .filter(|(_, &e)| {
                let ins = self.ins(e);
                (is_branch(ins.op) || (ins.op == Op::Jal && ins.rd == 0)) && target(ins) == h
            })
            .map(|(&s, _)| s)
            .max()
    }

    fn next_block(&self, b: usize) -> usize {
        self.f.blocks[&b] + 1
    }

    /// Structure blocks from `start` while they lie in [start, stop).
    fn seq(&mut self, start: usize, stop: usize, depth: usize) -> Result<Exit, Fail> {
        // Each nested if or loop recurses here (three frames per loop): past MAX_LIFT_DEPTH the
        // function is kept as assembly rather than risking the 1 MiB wasm stack (tests/stack_budget.rs).
        if depth > MAX_LIFT_DEPTH {
            let at = self.ins(start.min(self.prog.instrs.len() - 1));
            return fail(at, format!("nested more than {MAX_LIFT_DEPTH} levels deep"));
        }
        let mut b = start;
        let mut first = true;
        loop {
            if !self.f.blocks.contains_key(&b) || b >= stop || (b < start) {
                return Ok(Exit::Block(b));
            }
            if !first || self.loops.last().map_or(true, |l| l.0 != b) {
                if let Some(p) = self.back_edge_source(b) {
                    if self.loops.last().map_or(true, |l| l.0 != b) {
                        match self.lift_loop(b, p, stop, depth)? {
                            Exit::Block(e) => {
                                b = e;
                                first = false;
                                continue;
                            }
                            Exit::Done => return Ok(Exit::Done),
                        }
                    }
                }
            }
            first = false;
            self.reset_state(b);
            let end = self.f.blocks[&b];
            let term = self.ins(end);
            if is_branch(term.op) {
                self.run_block(b, end.checked_sub(1).filter(|&x| x >= b), depth)?;
                let (t, fl) = (target(term), end + 1);
                let keep = [term.rs1, term.rs2];
                self.materialize(b, depth, &keep);
                let c = self.cond(term)?;
                self.note(term.line as u32);
                if let Some(&(h, e)) = self.loops.last() {
                    if t == e {
                        self.emit(depth, format!("if ({}) break;", c.render()), &[]);
                        b = fl;
                        continue;
                    }
                    if t == h {
                        self.emit(depth, format!("if ({}) continue;", c.render()), &[]);
                        b = fl;
                        continue;
                    }
                }
                if (t > stop || t <= b) && self.ends_in_return(t) {
                    self.emit(depth, format!("if ({}) {{", c.render()), &[]);
                    let saved = (self.state.clone(), self.sp, self.ra_ok);
                    self.inline_return(t, depth + 1)?;
                    (self.state, self.sp, self.ra_ok) = saved;
                    self.emit(depth, "}".into(), &[term.line as u32]);
                    b = fl;
                    continue;
                }
                if t <= b {
                    return fail(term, "backward branch that is not a loop");
                }
                if t > stop {
                    return fail(term, "branch leaves its enclosing region");
                }
                self.emit(depth, format!("if ({}) {{", c.negate().render()), &[]);
                let then_exit = self.seq(fl, t, depth + 1)?;
                let then_exit = self.close(then_exit, depth + 1, term)?;
                match then_exit {
                    Exit::Block(x) if x == t => {
                        self.emit(depth, "}".into(), &[term.line as u32]);
                        b = t;
                    }
                    Exit::Done => {
                        self.emit(depth, "}".into(), &[term.line as u32]);
                        b = t;
                    }
                    Exit::Block(j) if j > t && j <= stop => {
                        let jl = self.prog.instrs[self.f.blocks.range(..t).next_back().map(|(_, &e)| e).unwrap_or(t)].line as u32;
                        self.emit(depth, "} else {".into(), &[jl]);
                        let else_exit = self.seq(t, j, depth + 1)?;
                        match self.close(else_exit, depth + 1, term)? {
                            Exit::Block(x) if x == j => {}
                            Exit::Done => {}
                            _ => return fail(term, "if/else arms do not rejoin"),
                        }
                        self.emit(depth, "}".into(), &[jl]);
                        b = j;
                    }
                    _ => return fail(term, "if arm does not rejoin"),
                }
                continue;
            }
            if term.op == Op::Jal && term.rd == 0 {
                self.run_block(b, end.checked_sub(1).filter(|&x| x >= b), depth)?;
                let t = target(term);
                self.note(term.line as u32);
                if self.ends_in_return(t) {
                    return self.inline_return(t, depth);
                }
                self.materialize(b, depth, &[]);
                let loop_edge = self.loops.last().is_some_and(|&(h, e)| t == h || t == e);
                if t > b && t < stop && !loop_edge && self.f.blocks.contains_key(&t) {
                    b = t;
                    continue;
                }
                return Ok(Exit::Block(t));
            }
            if is_ret(term) {
                self.run_block(b, end.checked_sub(1).filter(|&x| x >= b), depth)?;
                return self.finish_return(term, depth);
            }
            if matches!(term.op, Op::Ecall | Op::Ebreak) {
                self.run_block(b, end.checked_sub(1).filter(|&x| x >= b), depth)?;
                if !self.f.is_entry {
                    return fail(term, "ecall inside a function (only the program's final ecall is lifted)");
                }
                self.note(term.line as u32);
                let r = self.ret_value(term)?;
                self.note_outputs(depth);
                self.emit(depth, r, &[]);
                return Ok(Exit::Done);
            }
            // plain fallthrough
            self.run_block(b, Some(end), depth)?;
            let n = self.next_block(b);
            if self.ends_in_return(n) {
                return self.inline_return(n, depth);
            }
            self.materialize(b, depth, &[]);
            b = n;
        }
    }

    /// Turn a region exit to the loop head/exit into continue/break.
    fn close(&mut self, ex: Exit, depth: usize, at: &AsmInstr) -> Result<Exit, Fail> {
        if let (Exit::Block(x), Some(&(h, e))) = (&ex, self.loops.last()) {
            if *x == h {
                self.emit(depth, "continue;".into(), &[at.line as u32]);
                return Ok(Exit::Done);
            }
            if *x == e {
                self.emit(depth, "break;".into(), &[at.line as u32]);
                return Ok(Exit::Done);
            }
        }
        Ok(ex)
    }

    /// A block chain that only falls through to a `ret` (the epilogue).
    /// A branch-free chain of blocks (fallthrough or unconditional jumps) that ends the
    /// function: a `ret`, or the program's final ecall in the entry function.
    fn ends_in_return(&self, mut b: usize) -> bool {
        for _ in 0..8 {
            let Some(&end) = self.f.blocks.get(&b) else { return false };
            let t = self.ins(end);
            if is_ret(t) || (self.f.is_entry && matches!(t.op, Op::Ecall | Op::Ebreak)) {
                return true;
            }
            if t.op == Op::Jal && t.rd == 0 {
                b = target(t);
                continue;
            }
            if is_branch(t.op) || t.op == Op::Jal || t.op == Op::Jalr || matches!(t.op, Op::Ecall | Op::Ebreak) {
                return false;
            }
            b = end + 1;
        }
        false
    }

    /// Continue symbolic execution along that chain without materializing, then return.
    fn inline_return(&mut self, mut b: usize, depth: usize) -> Result<Exit, Fail> {
        loop {
            let end = self.f.blocks[&b];
            let term = self.ins(end);
            let body_end = end.checked_sub(1).filter(|&x| x >= b);
            if is_ret(term) {
                self.run_block(b, body_end, depth)?;
                return self.finish_return(term, depth);
            }
            if matches!(term.op, Op::Ecall | Op::Ebreak) {
                self.run_block(b, body_end, depth)?;
                self.note(term.line as u32);
                let r = self.ret_value(term)?;
                self.note_outputs(depth);
                self.emit(depth, r, &[]);
                return Ok(Exit::Done);
            }
            if term.op == Op::Jal && term.rd == 0 {
                self.run_block(b, body_end, depth)?;
                self.note(term.line as u32);
                b = target(term);
                continue;
            }
            self.run_block(b, Some(end), depth)?;
            b = end + 1;
        }
    }

    fn finish_return(&mut self, term: &AsmInstr, depth: usize) -> Result<Exit, Fail> {
        if self.sp != 0 {
            return fail(term, "returns with the stack pointer not restored");
        }
        if !self.ra_ok {
            return fail(term, "returns after a call without restoring ra");
        }
        self.note(term.line as u32);
        let r = self.ret_value(term)?;
        self.note_outputs(depth);
        self.emit(depth, r, &[]);
        Ok(Exit::Done)
    }

    fn lift_loop(&mut self, h: usize, p: usize, stop: usize, depth: usize) -> Result<Exit, Fail> {
        let pend = self.f.blocks[&p];
        let pt = self.ins(pend);
        let exit = pend + 1;
        if exit > stop {
            return fail(pt, "loop leaves its enclosing region");
        }
        let hend = self.f.blocks[&h];
        let ht = self.ins(hend);
        self.loops.push((h, exit));
        let result = if pt.op == Op::Jal && is_branch(ht.op) && target(ht) == exit && h != p {
            // while: the head tests and leaves, the latch jumps back
            self.reset_state(h);
            let mark = self.lines.len();
            let saved_asm = self.pending_asm.clone();
            self.run_block(h, hend.checked_sub(1).filter(|&x| x >= h), depth + 1)?;
            let keep = [ht.rs1, ht.rs2];
            self.materialize(h, depth + 1, &keep);
            let c = self.cond(ht)?;
            let head_lines: Vec<Line> = self.lines.drain(mark..).collect();
            self.note(ht.line as u32);
            if head_lines.is_empty() {
                let mut asm = std::mem::take(&mut self.pending_asm);
                asm.extend(saved_asm);
                self.pending_asm = asm;
                self.emit(depth, format!("while ({}) {{", c.negate().render()), &[]);
            } else {
                self.emit(depth, "while (1) {".into(), &[ht.line as u32]);
                for mut l in head_lines {
                    l.depth = depth + 1;
                    self.lines.push(l);
                }
                self.emit(depth + 1, format!("if ({}) break;", c.render()), &[]);
            }
            let body = self.seq(hend + 1, exit, depth + 1)?;
            match body {
                Exit::Block(x) if x == h => {}
                Exit::Block(x) if x == exit => self.emit(depth + 1, "break;".into(), &[pt.line as u32]),
                Exit::Done => {}
                _ => return fail(pt, "loop body does not return to its head"),
            }
            self.emit(depth, "}".into(), &[pt.line as u32]);
            Ok(Exit::Block(exit))
        } else if is_branch(pt.op) && target(pt) == h {
            // do/while: the latch tests and jumps back
            self.emit(depth, "do {".into(), &[self.ins(h).line as u32]);
            let body = self.seq_loop_body(h, p, depth + 1)?;
            if !body {
                return fail(pt, "do/while body has another exit");
            }
            // latch block
            self.reset_state(p);
            self.run_block(p, pend.checked_sub(1).filter(|&x| x >= p), depth + 1)?;
            let keep = [pt.rs1, pt.rs2];
            self.materialize(p, depth + 1, &keep);
            let c = self.cond(pt)?;
            self.note(pt.line as u32);
            self.emit(depth, format!("}} while ({});", c.render()), &[]);
            Ok(Exit::Block(exit))
        } else if pt.op == Op::Jal && pt.rd == 0 {
            // general loop: the latch jumps back, exits are breaks or inlined returns
            self.emit(depth, "while (1) {".into(), &[self.ins(h).line as u32]);
            match self.seq(h, exit, depth + 1)? {
                Exit::Block(x) if x == h => {}
                Exit::Block(x) if x == exit => self.emit(depth + 1, "break;".into(), &[pt.line as u32]),
                Exit::Done => {}
                _ => return fail(pt, "loop body does not return to its head"),
            }
            self.emit(depth, "}".into(), &[pt.line as u32]);
            Ok(Exit::Block(exit))
        } else {
            fail(pt, "loop shape not recognized (irreducible or multi-exit)")
        };
        self.loops.pop();
        result
    }

    /// Body of a do/while from h up to (not including) the latch block p; true when it reaches p.
    fn seq_loop_body(&mut self, h: usize, p: usize, depth: usize) -> Result<bool, Fail> {
        if h == p {
            return Ok(true);
        }
        // first block is the head itself: run it as a normal block but do not treat it as a new loop
        let ex = self.seq(h, p, depth)?;
        Ok(matches!(ex, Exit::Block(x) if x == p))
    }
}

fn lift_function(
    prog: &Program,
    src: &[&str],
    f: &Func,
    sums: &HashMap<usize, Summary>,
    names: &HashMap<usize, String>,
    reserved: &HashSet<String>,
) -> Result<Vec<Line>, Fail> {
    let reset = |unsigned: HashSet<String>| {
        RCX.with(|c| {
            let mut c = c.borrow_mut();
            c.unsigned = unsigned;
            c.signed_use.borrow_mut().clear();
            c.unsigned_use.borrow_mut().clear();
        })
    };
    let set_split = |plan: Option<Plan>| {
        RCX.with(|c| {
            let mut c = c.borrow_mut();
            c.split = plan;
            c.escapes.borrow_mut().clear();
            c.split_fail.set(false);
        })
    };
    // Locals only ever used as unsigned operands get the unsigned type (and lose their casts).
    let unsigned_of = |params: &HashSet<String>| -> HashSet<String> {
        RCX.with(|c| {
            let c = c.borrow();
            let s = c.signed_use.borrow();
            let u = c.unsigned_use.borrow();
            u.iter().filter(|v| !s.contains(*v) && !params.contains(*v)).cloned().collect()
        })
    };
    reset(HashSet::new());
    set_split(None);
    let mut pass = lift_function_once(prog, src, f, sums, names, reserved, None)?;
    // Frame mode: try the frame split into separate locals; keep the frame array when it fails.
    let mut layout: Option<Plan> = None;
    if let Some(plan) = pass.plan.take() {
        reset(HashSet::new());
        set_split(Some(plan.clone()));
        match lift_function_once(prog, src, f, sums, names, reserved, Some(&plan)) {
            Ok(p) if !RCX.with(|c| c.borrow().split_fail.get()) => {
                pass = p;
                layout = Some(plan);
            }
            _ => {
                reset(HashSet::new());
                set_split(None);
                pass = lift_function_once(prog, src, f, sums, names, reserved, None)?;
            }
        }
    }
    let unsigned = unsigned_of(&pass.params);
    let result = if unsigned.is_empty() {
        Ok(pass.lines)
    } else {
        reset(unsigned);
        set_split(layout.clone());
        lift_function_once(prog, src, f, sums, names, reserved, layout.as_ref()).map(|r| r.lines)
    };
    reset(HashSet::new());
    set_split(None);
    result
}

/// One lift of a function; `plan` is the frame split (frame mode only).
struct Pass {
    lines: Vec<Line>,
    /// parameter names (typed int whatever their uses)
    params: HashSet<String>,
    /// frame mode without a split: the split to try next, when one fits
    plan: Option<Plan>,
}

fn lift_function_once(
    prog: &Program,
    src: &[&str],
    f: &Func,
    sums: &HashMap<usize, Summary>,
    names: &HashMap<usize, String>,
    reserved: &HashSet<String>,
    plan: Option<&Plan>,
) -> Result<Pass, Fail> {
    if let Some(p) = &f.problem {
        return Err(Fail { line: p.line, message: p.message.clone() });
    }
    let summary = sums.get(&f.start).cloned().unwrap_or_default();
    let returns = summary.returns;
    let live = liveness(prog, f, sums, returns);
    let entry_live = live[&usize::MAX].clone();
    let params: Vec<String> = ARG_REGS[..summary.params].iter().map(|&r| abi_name(r).to_string()).collect();
    for r in &entry_live {
        if !f.is_entry && !ARG_REGS[..summary.params].contains(r) {
            return Err(Fail { line: prog.instrs[f.start].line, message: format!("reads {} before writing it", abi_name(*r)) });
        }
    }
    // sp offset at each block start (must agree across predecessors)
    let mut sp_at: HashMap<usize, i32> = HashMap::new();
    sp_at.insert(f.start, 0);
    let mut work = vec![f.start];
    while let Some(b) = work.pop() {
        let mut sp = sp_at[&b];
        let end = f.blocks[&b];
        for i in b..=end {
            let ins = &prog.instrs[i];
            if ins.rd == 2 && ins.op == Op::Addi && ins.rs1 == 2 {
                sp = sp.wrapping_add(ins.imm);
            }
        }
        let t = &prog.instrs[end];
        let mut succ = Vec::new();
        if is_branch(t.op) {
            succ.push(target(t));
            succ.push(end + 1);
        } else if t.op == Op::Jal && t.rd == 0 {
            succ.push(target(t));
        } else if !(is_ret(t) || matches!(t.op, Op::Ecall | Op::Ebreak | Op::Jalr)) {
            succ.push(end + 1);
        }
        for s in succ {
            if !f.blocks.contains_key(&s) {
                continue;
            }
            match sp_at.get(&s) {
                Some(&x) if x != sp => return Err(Fail { line: t.line, message: "stack depth differs between paths".into() }),
                Some(_) => {}
                None => {
                    sp_at.insert(s, sp);
                    work.push(s);
                }
            }
        }
    }
    let mut used_names: HashSet<String> = reserved.clone();
    for r in 0..32u8 {
        used_names.insert(abi_name(r).to_string());
    }
    let base_names = used_names.clone();
    if let Some(p) = plan {
        used_names.extend(p.objs.iter().map(|o| o.name.clone()));
    }
    // Frame mode when the function takes a stack address, reads sp as a value or accesses a
    // stack slot at a partial width: every stack access then goes through one local array.
    let needs_frame = f.body.iter().any(|&i| {
        let ins = &prog.instrs[i];
        let mem = matches!(ins.op, Op::Lb | Op::Lh | Op::Lw | Op::Lbu | Op::Lhu | Op::Sb | Op::Sh | Op::Sw);
        (ins.rs1 == 2 && !mem && !(ins.op == Op::Addi && ins.rd == 2))
            || (ins.rs1 == 2 && mem && !matches!(ins.op, Op::Lw | Op::Sw))
            || (ins.rs2 == 2 && !matches!(ins.op, Op::Lui | Op::Auipc | Op::Jal | Op::Jalr))
    });
    let frame = if needs_frame {
        let mut min_sp = 0i32;
        for (&b, &end) in &f.blocks {
            let mut sp = sp_at.get(&b).copied().unwrap_or(0);
            for i in b..=end {
                let ins = &prog.instrs[i];
                if ins.rd == 2 && ins.op == Op::Addi && ins.rs1 == 2 {
                    sp = sp.wrapping_add(ins.imm);
                    min_sp = min_sp.min(sp);
                }
            }
        }
        let n = (-min_sp + 3) / 4 * 4;
        if n <= 0 {
            return Err(Fail { line: prog.instrs[f.start].line, message: "uses the stack without a frame".into() });
        }
        Some(n)
    } else {
        None
    };
    let mut cx = Cx {
        prog,
        src,
        f,
        sums,
        names,
        returns,
        live_out: live,
        state: HashMap::new(),
        sp_at,
        sp: 0,
        slot_names: HashMap::new(),
        save_slots: HashMap::new(),
        ra_ok: true,
        lines: Vec::new(),
        pending_asm: Vec::new(),
        last_line: 0,
        bad_addr: None,
        frame,
        plan: plan.cloned(),
        accs: Vec::new(),
        base_hints: HashMap::new(),
        declared: params.iter().cloned().collect(),
        seen: HashSet::new(),
        predeclare: BTreeSet::new(),
        reg_locals: BTreeSet::new(),
        params: params.clone(),
        param_rename: HashMap::new(),
        tmp: 0,
        loops: Vec::new(),
        used_names,
        live_cache: RefCell::new(HashMap::new()),
        zero_inits: Vec::new(),
        observed: if f.is_entry { RCX.with(|c| c.borrow().observed.clone()) } else { None },
    };
    if f.is_entry {
        // the simulator starts every register other than sp at zero
        for r in &entry_live {
            cx.state.insert(*r, E::Const(0));
        }
    }
    // The entry block's initial zero state must survive the first reset_state.
    let entry_state = cx.state.clone();
    let body_exit = {
        cx.sp = 0;
        let saved = entry_state;
        // seq resets state at block start; seed the entry block by running it once here when it has initial values
        if !saved.is_empty() {
            cx.state = saved.clone();
        }
        cx.seq_entry(saved)?
    };
    match body_exit {
        Exit::Done => {}
        Exit::Block(_) => return Err(Fail { line: prog.instrs[f.start].line, message: "function end not found".into() }),
    }
    let first_line = prog.instrs[f.start].line as u32;
    let last_line = f.body.iter().next_back().map(|&i| prog.instrs[i].line as u32).unwrap_or(first_line);
    let ret_ty = if f.is_entry || returns { "int" } else { "void" };
    let param_list: Vec<String> = ARG_REGS[..summary.params]
        .iter()
        .map(|&r| format!("int {}", cx.param_rename.get(&r).cloned().unwrap_or_else(|| abi_name(r).to_string())))
        .collect();
    let mut out = vec![Line { depth: 0, text: format!("{ret_ty} {}({}) {{", f.name, param_list.join(", ")), asm: vec![first_line] }];
    match (frame, plan) {
        (Some(_), Some(p)) => {
            for o in &p.objs {
                out.push(Line { depth: 1, text: o.decl(), asm: vec![first_line] });
            }
        }
        (Some(n), None) => out.push(Line { depth: 1, text: format!("int frame[{}];", n / 4), asm: vec![first_line] }),
        _ => {}
    }
    let mut decl: BTreeSet<String> = cx.predeclare.clone();
    decl.extend(cx.reg_locals.iter().cloned());
    for p in &params {
        decl.remove(p);
    }
    for r in cx.param_rename.values() {
        decl.remove(r);
    }
    for d in decl {
        if cx.declared.contains(&d) && !cx.reg_locals.contains(&d) {
            continue;
        }
        out.push(Line { depth: 1, text: format!("{} {d} = 0;", Cx::ty(&d)), asm: vec![first_line] });
    }
    if let Some(line) = cx.bad_addr {
        return Err(Fail { line: line as usize, message: "uses an address outside the data segment (code addresses move when compiled back)".into() });
    }
    let mut body: Vec<Line> = cx.lines.drain(..).collect();
    make_for_loops(&mut body);
    // The entry's starting zeros are already in the declarations (`int a0 = 0;`): drop the
    // `a0 = 0;` lines that would repeat them, unless a for loop took one as its init.
    let zero_inits: HashSet<String> = cx.zero_inits.iter().map(|n| format!("{n} = 0;")).collect();
    while body.first().is_some_and(|l| l.depth == 1 && zero_inits.contains(&l.text)) {
        body.remove(0);
    }
    out.extend(body);
    out.push(Line { depth: 0, text: "}".into(), asm: vec![last_line] });
    let mut pnames: HashSet<String> = params.iter().cloned().collect();
    pnames.extend(cx.param_rename.values().cloned());
    let next = match (frame, plan) {
        (Some(n), None) => {
            let escapes = RCX.with(|c| c.borrow().escapes.borrow().clone());
            let saves: BTreeSet<i32> = cx.save_slots.keys().map(|k| k + n).collect();
            frame::plan(&cx.accs, &escapes, &cx.base_hints, &saves, n, params.len(), &base_names)
        }
        _ => None,
    };
    Ok(Pass { lines: out, params: pnames, plan: next })
}

fn mentions(text: &str, name: &str) -> bool {
    text.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_')).any(|w| w == name)
}

/// `init; while (cond) { ...; step; }` with the same variable in all three becomes a for loop.
/// Skipped when the body has a `continue` (it would run the step, the while does not).
fn make_for_loops(lines: &mut Vec<Line>) {
    let mut k = 1;
    while k < lines.len() {
        let ok = (|| {
            let head = &lines[k];
            let cond = head.text.strip_prefix("while (")?.strip_suffix(") {")?.to_string();
            let d = head.depth;
            let init = &lines[k - 1];
            if init.depth != d {
                return None;
            }
            let (decl, rest) = match init.text.strip_prefix("int ").or_else(|| init.text.strip_prefix("unsigned ")) {
                Some(r) => (true, r),
                None => (false, init.text.as_str()),
            };
            let (var, _) = rest.split_once(" = ")?;
            if crate::lift::ident(var).is_none() && !var.starts_with('v') || !mentions(&cond, var) {
                return None;
            }
            let close = (k + 1..lines.len()).find(|&j| lines[j].depth == d)?;
            if lines[close].text != "}" || close < k + 2 {
                return None;
            }
            let step = &lines[close - 1];
            if step.depth != d + 1 || !step.text.starts_with(&format!("{var} ")) || step.text.contains("int ") {
                return None;
            }
            if lines[k + 1..close].iter().any(|l| l.text == "continue;" || l.text.ends_with("continue;")) {
                return None;
            }
            if decl && lines[close + 1..].iter().any(|l| mentions(&l.text, var)) {
                return None;
            }
            let init_text = init.text.trim_end_matches(';').to_string();
            let step_text = step.text.trim_end_matches(';').to_string();
            Some((init_text, cond, step_text, close))
        })();
        if let Some((init_text, cond, step_text, close)) = ok {
            let step = lines.remove(close - 1);
            let init = lines.remove(k - 1);
            let head = &mut lines[k - 1];
            head.text = format!("for ({init_text}; {cond}; {step_text}) {{");
            head.asm.extend(init.asm);
            head.asm.extend(step.asm);
            head.asm.sort_unstable();
            head.asm.dedup();
        } else {
            k += 1;
        }
    }
}

impl<'a> Cx<'a> {
    /// `seq` from the function entry, keeping any initial register values for the first block.
    fn seq_entry(&mut self, initial: HashMap<u8, E>) -> Result<Exit, Fail> {
        if initial.is_empty() {
            return self.seq(self.f.start, usize::MAX, 1);
        }
        // Materialize the initial zeros as register locals so every block sees them.
        for (r, e) in initial {
            let name = Cx::reg_name(r);
            self.reg_locals.insert(name.clone());
            self.zero_inits.push(name.clone());
            self.emit(1, format!("{name} = {};", e.render()), &[self.prog.instrs[self.f.start].line as u32]);
        }
        self.state.clear();
        self.seq(self.f.start, usize::MAX, 1)
    }
}

/// Lift RV32IM assembly to C in the subset `c_to_asm` accepts.
pub fn lift_to_c(src: &str, opts: &LiftOptions) -> Result<LiftResult, LiftError> {
    let mut prog0 = assemble(src).map_err(|errs| LiftError { line: errs[0].line, message: format!("assembly error: {}", errs[0].message) })?;
    if prog0.instrs.is_empty() {
        return Err(LiftError { line: 0, message: "nothing to lift: no instructions".into() });
    }
    let end_index = prog0.instrs.len();
    let start = |prog: &Program| {
        let label = opts.entry.as_ref().and_then(|l| prog.labels.iter().find(|(n, a)| n == l && *a < crate::DATA_BASE));
        label.map_or(0, |(_, a)| (*a / 4) as usize)
    };
    let entry_index = start(&prog0);
    let prints = mark_prints(&mut prog0, entry_index, end_index)?;
    // A program that runs off its last instruction ends there (the simulator halts cleanly):
    // lift it as if an ecall followed, mapped back to the last real instruction.
    let last = prog0.instrs.last().unwrap();
    let targets_end = prog0.instrs.iter().any(|i| (is_branch(i.op) || i.op == Op::Jal) && target(i) == end_index);
    let falls_off = targets_end || !(matches!(last.op, Op::Ecall | Op::Ebreak | Op::Jalr) || (last.op == Op::Jal && last.rd == 0));
    let real_lines = src.lines().count() as u32;
    let last_real_line = last.line as u32;
    let extended;
    let (src, mut prog) = if falls_off {
        extended = format!("{src}\n.text\necall\n");
        let mut prog = assemble(&extended).map_err(|errs| LiftError { line: errs[0].line, message: format!("assembly error: {}", errs[0].message) })?;
        // The ecall added here is the end, whatever a7 holds.
        mark_prints(&mut prog, entry_index, end_index)?;
        (extended.as_str(), prog)
    } else {
        (src, prog0)
    };
    if prog.instrs.is_empty() {
        return Err(LiftError { line: 0, message: "nothing to lift: no instructions".into() });
    }
    // `beq x0, x0, L` is a jump; `bne x0, x0, L` never branches.
    for ins in prog.instrs.iter_mut() {
        if is_branch(ins.op) && ins.rs1 == ins.rs2 {
            if matches!(ins.op, Op::Beq | Op::Bge | Op::Bgeu) {
                ins.op = Op::Jal;
                ins.rd = 0;
            } else {
                ins.op = Op::Addi;
                ins.rd = 0;
                ins.rs1 = 0;
                ins.imm = 0;
            }
        }
    }
    let src_lines: Vec<&str> = src.lines().collect();
    let mut text_labels: HashMap<usize, String> = HashMap::new();
    for (name, addr) in &prog.labels {
        if *addr < crate::DATA_BASE {
            text_labels.entry((*addr / 4) as usize).or_insert_with(|| name.clone());
        }
    }
    let entry = match &opts.entry {
        Some(l) => match prog.labels.iter().find(|(n, a)| n == l && *a < crate::DATA_BASE) {
            Some((_, a)) => (*a / 4) as usize,
            None => return Err(LiftError { line: 0, message: format!("entry label '{l}' not found") }),
        },
        None => 0,
    };
    // discover functions
    let mut funcs: BTreeMap<usize, Func> = BTreeMap::new();
    let mut todo = vec![(entry, true)];
    let mut total_blocks = 0usize;
    while let Some((s, is_entry)) = todo.pop() {
        if funcs.contains_key(&s) {
            continue;
        }
        let mut callees = BTreeSet::new();
        let (body, blocks, problem) = explore(&prog, s, &mut callees);
        total_blocks += blocks.len();
        let mut saves = HashSet::new();
        if let Some(&end) = blocks.get(&s) {
            let mut written = HashSet::new();
            for i in s..=end {
                let ins = &prog.instrs[i];
                if ins.op == Op::Sw && ins.rs1 == 2 && is_saved_reg(ins.rs2) && !written.contains(&ins.rs2) {
                    saves.insert(i);
                }
                if !is_branch(ins.op) && !matches!(ins.op, Op::Sb | Op::Sh | Op::Sw) {
                    written.insert(ins.rd);
                }
            }
        }
        funcs.insert(s, Func { start: s, name: String::new(), body, blocks, is_entry, problem, saves });
        for c in callees {
            todo.push((c, false));
        }
    }
    let mut warnings = Vec::new();
    if total_blocks > opts.max_blocks {
        return Ok(kept_whole(&prog, src, format!("{total_blocks} basic blocks exceed max_blocks ({})", opts.max_blocks)));
    }
    // a function's start must not sit inside another function's body
    // names
    let entry_stub = {
        let f = &funcs[&entry];
        f.body.len() == 2 && is_call(&prog.instrs[entry]) && matches!(prog.instrs[entry + 1].op, Op::Ecall) && f.body.contains(&(entry + 1))
    };
    let stub_target = entry_stub.then(|| target(&prog.instrs[entry]));
    let mut names: HashMap<usize, String> = HashMap::new();
    let mut taken: HashSet<String> = HashSet::new();
    for &s in funcs.keys() {
        let n = if Some(s) == stub_target || (s == entry && !entry_stub) {
            "main".to_string()
        } else {
            match text_labels.get(&s).and_then(|l| ident(l).or_else(|| ident(&format!("{l}_")))) {
                Some(l) => l,
                None => format!("f{s}"),
            }
        };
        let mut n2 = n.clone();
        let mut k = 1;
        while taken.contains(&n2) {
            n2 = format!("{n}_{k}");
            k += 1;
        }
        taken.insert(n2.clone());
        names.insert(s, n2);
    }
    for (s, f) in funcs.iter_mut() {
        f.name = names[s].clone();
    }
    // Observed outputs: in Registers mode the entry's final ecall reads every register it writes.
    let registers = match opts.outputs {
        Outputs::ReturnValue => false,
        Outputs::Registers => true,
        Outputs::Auto => match prog.labels.iter().find(|(n, a)| n == "main" && *a < crate::DATA_BASE) {
            None => true,
            Some((_, a)) => {
                let (body, _, _) = explore(&prog, (*a / 4) as usize, &mut BTreeSet::new());
                !body.iter().any(|&i| is_ret(&prog.instrs[i]))
            }
        },
    };
    let observed = registers.then(|| {
        let f = &funcs[&entry];
        let mut regs: BTreeSet<u8> = BTreeSet::new();
        for &i in &f.body {
            let ins = &prog.instrs[i];
            if !is_branch(ins.op) && !matches!(ins.op, Op::Sb | Op::Sh | Op::Sw | Op::Jal | Op::Jalr | Op::Ecall | Op::Ebreak | Op::Fence) && ins.rd > 2 && !(prints && matches!(ins.rd, 10 | 17)) {
                regs.insert(ins.rd);
            }
        }
        regs.into_iter().collect::<Vec<u8>>()
    });
    RCX.with(|c| {
        let mut c = c.borrow_mut();
        c.observed = observed;
        c.prints = prints;
    });
    // summaries to a fixpoint: params are the a-registers read before written, returns when a0 is written
    let mut sums: HashMap<usize, Summary> = funcs.keys().map(|&s| (s, Summary::default())).collect();
    for (&s, f) in &funcs {
        let writes_a0 = f.body.iter().any(|&i| {
            let ins = &prog.instrs[i];
            !is_branch(ins.op) && !matches!(ins.op, Op::Sb | Op::Sh | Op::Sw) && ins.rd == 10
        });
        sums.get_mut(&s).unwrap().returns = writes_a0 || f.is_entry;
    }
    for _ in 0..16 {
        let mut changed = false;
        for (&s, f) in &funcs {
            if f.is_entry {
                continue;
            }
            let returns = sums[&s].returns;
            let live = liveness(&prog, f, &sums, returns);
            let entry_live = &live[&usize::MAX];
            let params = ARG_REGS.iter().rposition(|r| entry_live.contains(r)).map_or(0, |p| p + 1);
            if params > sums[&s].params {
                sums.get_mut(&s).unwrap().params = params;
                changed = true;
            }
        }
        // a callee returns a value when any caller reads a0 after calling it
        for (&s, f) in &funcs {
            let returns = sums[&s].returns;
            let live = liveness(&prog, f, &sums, returns);
            for (&b, &end) in &f.blocks {
                let mut after = live[&b].clone();
                for i in (b..=end).rev() {
                    let ins = &prog.instrs[i];
                    if is_call(ins) && after.contains(&10) {
                        let t = target(ins);
                        if let Some(sum) = sums.get_mut(&t) {
                            if !sum.returns {
                                sum.returns = true;
                                changed = true;
                            }
                        }
                    }
                    let (u, d) = use_def_at(ins, &sums, returns, f.is_entry, f.saves.contains(&i));
                    for x in d {
                        after.remove(&x);
                    }
                    after.extend(u);
                }
            }
        }
        if !changed {
            break;
        }
    }
    if let Some(t) = stub_target {
        if sums[&t].params > 0 {
            warnings.push(LiftWarning { asm_line: prog.instrs[entry].line as u32, message: "main reads argument registers".into() });
        }
        sums.get_mut(&t).unwrap().returns = true;
    }
    let mut reserved: HashSet<String> = names.values().cloned().collect();
    // data segment: one global per data label, in address order, so addresses survive the round trip
    let mut data_labels: Vec<(u32, String)> = prog
        .labels
        .iter()
        .filter(|(_, a)| *a >= crate::DATA_BASE)
        .map(|(n, a)| (*a - crate::DATA_BASE, n.clone()))
        .collect();
    data_labels.sort();
    data_labels.dedup_by_key(|x| x.0);
    let data_len = prog.data.len() as u32;
    let mut regions: Vec<Region> = Vec::new();
    let mut starts: Vec<(u32, String)> = Vec::new();
    if data_len > 0 && data_labels.first().map_or(true, |x| x.0 > 0) {
        starts.push((0, "data0".to_string()));
    }
    starts.extend(data_labels.into_iter().filter(|x| x.0 < data_len));
    for (k, (start, label)) in starts.iter().enumerate() {
        let end = starts.get(k + 1).map_or(data_len, |x| x.0);
        if end <= *start {
            continue;
        }
        let base = label.strip_prefix("_g_").unwrap_or(label);
        let base = ident(base).unwrap_or_else(|| format!("data{start}"));
        let mut name = base.clone();
        let mut n = 1;
        while reserved.contains(&name) || (0..32u8).any(|r| abi_name(r) == name) || name.starts_with("tmp") {
            name = format!("{base}_{n}");
            n += 1;
        }
        reserved.insert(name.clone());
        let len = end - start;
        regions.push(Region { name, start: *start, len, word: start % 4 == 0 && len % 4 == 0 });
    }
    RCX.with(|c| {
        let mut c = c.borrow_mut();
        c.regions = regions.clone();
        c.data_len = data_len;
    });
    // emit: callees first in address order, main last
    let mut order: Vec<usize> = funcs.keys().copied().filter(|&s| !(entry_stub && s == entry)).collect();
    order.sort_by_key(|&s| (names[&s] == "main", s));
    let mut lines: Vec<Line> = Vec::new();
    let first_instr_line = prog.instrs[0].line as u32;
    for r in &regions {
        let line = src_lines
            .iter()
            .position(|l| l.trim_start().starts_with(&format!("{}:", starts.iter().find(|s| s.0 == r.start).map(|s| s.1.as_str()).unwrap_or(""))))
            .map_or(first_instr_line, |i| i as u32 + 1);
        let bytes = &prog.data[r.start as usize..(r.start + r.len) as usize];
        let text = if r.word {
            let words: Vec<String> = bytes.chunks(4).map(|c| i32::from_le_bytes([c[0], c[1], c[2], c[3]]).to_string()).collect();
            if r.len == 4 {
                format!("int {} = {};", r.name, words[0])
            } else if words.iter().all(|w| w == "0") {
                format!("int {}[{}];", r.name, words.len())
            } else {
                format!("int {}[{}] = {{{}}};", r.name, words.len(), words.join(", "))
            }
        } else if bytes.iter().all(|b| *b == 0) {
            format!("unsigned char {}[{}];", r.name, r.len)
        } else {
            let v: Vec<String> = bytes.iter().map(|b| b.to_string()).collect();
            format!("unsigned char {}[{}] = {{{}}};", r.name, r.len, v.join(", "))
        };
        lines.push(Line { depth: 0, text, asm: vec![line] });
    }
    let mut complete = true;
    for s in order {
        let f = &funcs[&s];
        if !lines.is_empty() {
            let prev = lines.last().map(|l| l.asm.clone()).unwrap_or_default();
            lines.push(Line { depth: 0, text: String::new(), asm: prev });
        }
        match lift_function(&prog, &src_lines, f, &sums, &names, &reserved) {
            Ok(mut ls) => lines.append(&mut ls),
            Err(e) => {
                complete = false;
                warnings.push(LiftWarning { asm_line: e.line as u32, message: format!("{}: {}", f.name, e.message) });
                lines.push(Line { depth: 0, text: format!("/* {} kept as assembly (line {}: {})", f.name, e.line, e.message.replace("*/", "* /")), asm: vec![e.line as u32] });
                for &i in &f.body {
                    let ins = &prog.instrs[i];
                    lines.push(Line { depth: 0, text: format!("   {}", ins.text.trim().replace("*/", "* /")), asm: vec![ins.line as u32] });
                }
                let last = f.body.iter().next_back().map(|&i| prog.instrs[i].line as u32).unwrap_or(1);
                lines.push(Line { depth: 0, text: "*/".into(), asm: vec![last] });
            }
        }
    }
    if prints {
        // Text that is only printed is in the printf lines already.
        let word = |text: &str, name: &str| text.split(|c: char| !c.is_ascii_alphanumeric() && c != '_').any(|w| w == name);
        if !regions.iter().any(|r| lines[regions.len()..].iter().any(|l| word(&l.text, &r.name))) {
            lines.drain(..regions.len());
            if lines.first().is_some_and(|l| l.text.is_empty()) {
                lines.remove(0);
            }
        }
        let first = vec![first_instr_line];
        lines.insert(0, Line { depth: 0, text: String::new(), asm: first.clone() });
        lines.insert(0, Line { depth: 0, text: "#include <stdio.h>".into(), asm: first });
    }
    let mut c = String::new();
    let mut line_map = Vec::new();
    for (k, l) in lines.iter().enumerate() {
        if !l.text.is_empty() {
            c.push_str(&"    ".repeat(l.depth));
            c.push_str(&l.text);
        }
        c.push('\n');
        line_map.push(LineMap { c_line: (k + 1) as u32, asm_lines: l.asm.clone() });
    }
    let mut line_map = line_map;
    let mut warnings = warnings;
    for m in line_map.iter_mut() {
        for l in m.asm_lines.iter_mut() {
            if *l > real_lines {
                *l = last_real_line;
            }
        }
        m.asm_lines.sort_unstable();
        m.asm_lines.dedup();
    }
    for w in warnings.iter_mut() {
        if w.asm_line > real_lines {
            w.asm_line = last_real_line;
        }
    }
    Ok(LiftResult { c, complete, warnings, line_map })
}

fn kept_whole(prog: &Program, src: &str, why: String) -> LiftResult {
    let first = prog.instrs[0].line as u32;
    let mut c = format!("/* kept as assembly: {why}\n");
    let mut line_map = vec![LineMap { c_line: 1, asm_lines: vec![first] }];
    for (k, ins) in prog.instrs.iter().enumerate() {
        c.push_str(&format!("   {}\n", ins.text.trim().replace("*/", "* /")));
        line_map.push(LineMap { c_line: (k + 2) as u32, asm_lines: vec![ins.line as u32] });
    }
    c.push_str("*/\n");
    let last = prog.instrs.last().map(|i| i.line as u32).unwrap_or(first);
    line_map.push(LineMap { c_line: (prog.instrs.len() + 2) as u32, asm_lines: vec![last] });
    let _ = src;
    LiftResult { c, complete: false, warnings: vec![LiftWarning { asm_line: first, message: why }], line_map }
}
