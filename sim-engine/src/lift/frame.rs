//! Frame splitting (Run U3): a function's stack frame as separate locals and arrays.
//!
//! A function that takes a stack address, reads sp as a value or touches a stack
//! slot at a partial width is lifted in frame mode. The first lift renders its whole
//! frame as one `int frame[N]` array and records every frame access; [`plan`] then
//! splits the frame into objects: an array where a slot is indexed or its address
//! escapes, a scalar where it is only read and written in place.
//!
//! An array pointer can still reach a neighbouring object, so the split is used only
//! when `c_to_asm` lays the declared objects out exactly as the original frame (same
//! order, same distances). Otherwise the function keeps the single frame array. Word
//! slots outside the declared objects that only `lw`/`sw k(sp)` touch become plain
//! named locals, exactly as in a function without frame mode.

use super::ident;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

/// One load or store whose address lies in the frame.
#[derive(Debug, Clone)]
pub(super) struct Access {
    /// Frame offset the address was formed from (`addi rd, sp, f`, or sp read at offset f).
    pub f: i32,
    /// Byte offset of the access: f plus every constant added to it.
    pub k: i32,
    /// The address also adds a register (an index).
    pub dynamic: bool,
    pub width: i32,
    /// C type of the access: the load's type, or the store's.
    pub ty: &'static str,
    pub load: bool,
    /// `lw`/`sw k(sp)` itself, not through a computed address.
    pub direct: bool,
    /// The instruction's comment when it is a single token (`x`, `a[0]`, `&s[0]`).
    pub hint: Option<String>,
}

/// A frame address used as a value (stored, passed, compared, kept in a local).
#[derive(Debug, Clone)]
pub(super) struct Escape {
    pub f: i32,
    pub k: i32,
    pub dynamic: bool,
}

impl Escape {
    /// sp plus a folded constant (`li t0, 4; slli; addi t0, t0, 32; add t0, t0, sp`): an
    /// element address whose array start is unknown, so it starts no array of its own
    /// when one already holds it (or ends right there).
    fn weak(&self) -> bool {
        self.f == 0 && self.k != 0 && !self.dynamic
    }
}

/// One declared object of a split frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Obj {
    pub name: String,
    /// Frame offset of its first byte.
    pub start: i32,
    pub len: i32,
    /// Element type of an array, or the scalar's type.
    pub ty: &'static str,
    /// Element width in bytes.
    pub ew: i32,
    pub array: bool,
    /// An aggregate (indexed, address taken or reached through a pointer), not a plain slot.
    pub agg: bool,
}

impl Obj {
    pub fn end(&self) -> i32 {
        self.start + self.len
    }

    pub fn decl(&self) -> String {
        if self.array {
            format!("{} {}[{}];", self.ty, self.name, self.len / self.ew)
        } else {
            format!("{} {} = 0;", self.ty, self.name)
        }
    }

    /// The object's address as an `int`.
    pub fn base(&self) -> String {
        if self.array {
            format!("(int)&{}[0]", self.name)
        } else {
            format!("(int)&{}", self.name)
        }
    }

    /// A load or store of C type `ty` reads the element type as declared.
    pub fn same_type(&self, ty: &str) -> bool {
        ty == self.ty
            || (ty == "char" && matches!(self.ty, "unsigned char" | "signed char"))
            || (ty == "short" && self.ty == "unsigned short")
    }
}

/// How a frame-mode function's frame is rendered.
#[derive(Debug, Clone, Default)]
pub(super) struct Plan {
    /// Declared objects in frame order (their declarations open the function).
    pub objs: Vec<Obj>,
    /// Frame offsets of word slots that become plain locals.
    pub free: HashSet<i32>,
}

impl Plan {
    /// The object holding bytes [at, at + width).
    pub fn holding(&self, at: i32, width: i32) -> Option<&Obj> {
        self.objs.iter().find(|o| at >= o.start && at + width <= o.end())
    }

    /// The object a pointer formed at `at` belongs to (one past an array's end counts).
    pub fn pointing(&self, at: i32) -> Option<&Obj> {
        self.holding(at, 1).or_else(|| self.objs.iter().find(|o| o.array && at == o.end()))
    }
}

/// The offset an address was formed from: the `addi rd, sp, f` base, or for an address
/// built from sp itself plus constants (`(i << 2) + 32 + sp`), the constant sum.
pub(super) fn anchor(f: i32, k: i32) -> i32 {
    if f != 0 {
        f
    } else {
        k
    }
}

/// `x`, `&x`, `a[0]`, `a[…]` → (name, bracketed).
fn parse_hint(tok: &str) -> Option<(String, bool)> {
    let t = tok.strip_prefix('&').unwrap_or(tok);
    if let Some((name, _)) = t.split_once('[') {
        return ident(name).map(|n| (n, true));
    }
    ident(t).map(|n| (n, false))
}

#[derive(Debug, Clone)]
struct Item {
    start: i32,
    end: i32,
    /// Indexed or address taken: the extent past the accesses seen is unknown.
    open: bool,
    name: Option<String>,
    /// Named by a plain comment (`&x`, `x`): one variable, so it never grows past its accesses.
    scalar: bool,
}

fn merge(items: &mut Vec<Item>) {
    items.sort_by_key(|i| (i.start, i.end));
    let mut out: Vec<Item> = Vec::new();
    for it in items.drain(..) {
        match out.last_mut() {
            Some(cur) if it.start < cur.end => {
                cur.end = cur.end.max(it.end);
                cur.open |= it.open;
                if cur.name.is_none() {
                    cur.name = it.name;
                    cur.scalar = it.scalar;
                } else if it.name.is_some() && !it.scalar {
                    cur.scalar = false;
                }
            }
            _ => out.push(it),
        }
    }
    *items = out;
}

fn unique(base: &str, taken: &mut HashSet<String>, sep: &str) -> String {
    let mut name = base.to_string();
    let mut k = 2;
    while taken.contains(&name) || name.starts_with("tmp") {
        name = format!("{base}{sep}{k}");
        k += 1;
    }
    taken.insert(name.clone());
    name
}

/// The type for a set of byte loads/stores of width `w` (the load types decide signedness).
fn narrow_type(w: i32, loads: &[&'static str]) -> &'static str {
    match w {
        2 => {
            if !loads.is_empty() && loads.iter().all(|t| *t == "unsigned short") {
                "unsigned short"
            } else {
                "short"
            }
        }
        1 => {
            if !loads.is_empty() && loads.iter().all(|t| *t == "signed char") {
                "signed char"
            } else {
                "unsigned char"
            }
        }
        _ => "int",
    }
}

/// `c_to_asm` frame placement: parameters from offset 32, then each declaration in
/// order, scalars 4-byte aligned in 4 bytes, arrays 8-byte aligned and rounded up to 4.
/// Returns each object's new offset.
fn translator_layout(objs: &[Obj], params: usize) -> Vec<i32> {
    let mut cur = 32 + 4 * params as i32;
    let mut out = Vec::new();
    for o in objs {
        if o.array {
            cur = (cur + 7) & !7;
            out.push(cur);
            cur += (o.len + 3) & !3;
        } else {
            cur = (cur + 3) & !3;
            out.push(cur);
            cur += 4;
        }
    }
    out
}

/// Split a frame of `n` bytes into objects, or `None` to keep the frame array.
pub(super) fn plan(
    accs: &[Access],
    escapes: &[Escape],
    base_hints: &HashMap<i32, String>,
    saves: &BTreeSet<i32>,
    n: i32,
    params: usize,
    taken: &HashSet<String>,
) -> Option<Plan> {
    if accs.iter().any(|a| a.k < 0 || a.k + a.width > n) || escapes.iter().any(|e| anchor(e.f, e.k) < 0 || anchor(e.f, e.k) > n) {
        return None;
    }
    // 1. Aggregates: every indexed access, address taken and access through a pointer,
    //    plus the translator's `name[k]` comments grouping elements of one array.
    let mut items: Vec<Item> = Vec::new();
    let mut groups: BTreeMap<String, (i32, i32, bool)> = BTreeMap::new();
    let mut group = |name: &str, lo: i32, hi: i32, open: bool| {
        let g = groups.entry(name.to_string()).or_insert((lo, hi, open));
        g.0 = g.0.min(lo);
        g.1 = g.1.max(hi);
        g.2 |= open;
    };
    for a in accs {
        let hint = a.hint.as_deref().and_then(parse_hint);
        if a.direct {
            if let Some((name, true)) = &hint {
                group(name, a.k, a.k + a.width, false);
            }
            continue;
        }
        let at = anchor(a.f, a.k);
        let hint = hint.or_else(|| base_hints.get(&a.f).filter(|_| a.f != 0).and_then(|h| parse_hint(h)));
        let (lo, hi) = if a.dynamic { (at, at + a.width) } else { (a.k.min(at), (a.k + a.width).max(at + 1)) };
        let name = hint.as_ref().map(|h| h.0.clone());
        if let Some((name, true)) = &hint {
            group(name, lo, hi, a.dynamic);
        }
        items.push(Item { start: lo, end: hi, open: a.dynamic, name, scalar: false });
    }
    for e in escapes.iter().filter(|e| !e.weak()) {
        let at = anchor(e.f, e.k);
        let hint = base_hints.get(&at).and_then(|h| parse_hint(h));
        if let Some((name, true)) = &hint {
            group(name, at, at + 1, true);
        }
        let scalar = hint.as_ref().is_some_and(|h| !h.1);
        items.push(Item { start: at, end: at + 1, open: true, name: hint.map(|h| h.0), scalar });
    }
    for (name, (lo, hi, open)) in groups {
        items.push(Item { start: lo, end: hi, open, name: Some(name), scalar: false });
    }
    merge(&mut items);
    // A direct access that straddles an aggregate's end belongs to it.
    loop {
        let mut grew = false;
        for a in accs.iter().filter(|a| a.direct) {
            if let Some(it) = items.iter_mut().find(|it| a.k >= it.start && a.k < it.end && a.k + a.width > it.end) {
                it.end = a.k + a.width;
                grew = true;
            }
        }
        if !grew {
            break;
        }
        merge(&mut items);
    }
    // 2. An indexed or escaping aggregate reaches up to the next aggregate or save slot,
    //    and when it is named (or every slot is, as the C translator annotates its
    //    output) only up to the next slot named differently.
    let direct_hints: BTreeMap<i32, Option<String>> = accs
        .iter()
        .filter(|a| a.direct)
        .map(|a| (a.k, a.hint.as_deref().and_then(parse_hint).map(|h| h.0)))
        .collect();
    let lowest = items.iter().map(|i| i.start).min().unwrap_or(0);
    let annotated = direct_hints.range(lowest..).all(|(_, h)| h.is_some());
    let extend = |items: &mut Vec<Item>| {
        for idx in 0..items.len() {
            if !items[idx].open || items[idx].scalar {
                continue;
            }
            let end = items[idx].end;
            let mut limit = items.get(idx + 1).map_or(n, |x| x.start);
            if let Some(s) = saves.range(end..).next() {
                limit = limit.min(*s);
            }
            if annotated || items[idx].name.is_some() {
                let mine = items[idx].name.as_deref();
                if let Some((o, _)) = direct_hints.range(end..limit).find(|(_, h)| h.is_some() && h.as_deref() != mine) {
                    limit = *o;
                }
            }
            items[idx].end = end.max(limit);
        }
        merge(items);
    };
    extend(&mut items);
    let weak: BTreeSet<i32> = escapes.iter().filter(|e| e.weak()).map(|e| e.k).collect();
    for k in weak {
        if !items.iter().any(|it| k >= it.start && k <= it.end) {
            items.push(Item { start: k, end: k + 1, open: true, name: None, scalar: false });
            merge(&mut items);
            extend(&mut items);
        }
    }
    // 3. Direct slots outside every aggregate: a scalar per offset; overlapping slots of
    //    different offsets or widths are one byte aggregate.
    let inside = |items: &[Item], k: i32| items.iter().any(|it| k >= it.start && k < it.end);
    let mut outside: Vec<&Access> = accs.iter().filter(|a| a.direct && !inside(&items, a.k)).collect();
    outside.sort_by_key(|a| (a.k, a.width));
    let mut slots: Vec<(i32, i32, Vec<&Access>)> = Vec::new();
    for a in outside {
        match slots.last_mut() {
            Some(s) if a.k < s.0 + s.1 => {
                s.1 = s.1.max(a.k + a.width - s.0);
                s.2.push(a);
            }
            _ => slots.push((a.k, a.width, vec![a])),
        }
    }
    struct Scalar {
        start: i32,
        width: i32,
        ty: &'static str,
        name: Option<String>,
    }
    let mut scalars: Vec<Scalar> = Vec::new();
    for (start, width, list) in slots {
        if list.iter().any(|a| a.k != start || a.width != width) {
            items.push(Item { start, end: start + width, open: false, name: None, scalar: false });
            continue;
        }
        let loads: Vec<&'static str> = list.iter().filter(|a| a.load).map(|a| a.ty).collect();
        let name = list.iter().find_map(|a| a.hint.as_deref().and_then(parse_hint).filter(|h| !h.1).map(|h| h.0));
        scalars.push(Scalar { start, width, ty: narrow_type(width, &loads), name });
    }
    merge(&mut items);
    // 4. The declared region spans the aggregates and narrow scalars; word scalars inside
    //    it are declared too (to keep the distances), the rest become plain locals.
    let pinned_bounds = items
        .iter()
        .map(|i| (i.start, i.end))
        .chain(scalars.iter().filter(|s| s.width != 4).map(|s| (s.start, s.start + s.width)));
    let (lo, hi) = pinned_bounds.fold((i32::MAX, i32::MIN), |(l, h), (s, e)| (l.min(s), h.max(e)));
    let mut free = HashSet::new();
    let mut taken = taken.clone();
    enum Pin {
        Agg(Item),
        Scalar(Scalar),
    }
    let mut pins: Vec<(i32, Pin)> = Vec::new();
    for s in scalars {
        if s.width == 4 && (s.start + 4 <= lo || s.start >= hi) {
            free.insert(s.start);
        } else {
            pins.push((s.start, Pin::Scalar(s)));
        }
    }
    for it in items {
        pins.push((it.start, Pin::Agg(it)));
    }
    pins.sort_by_key(|p| p.0);
    // 5. Types and names.
    let mut objs: Vec<Obj> = Vec::new();
    let mut counter = 0;
    for (_, p) in pins {
        match p {
            Pin::Scalar(s) => {
                let name = match s.name.filter(|n| !taken.contains(n)) {
                    Some(n) => {
                        taken.insert(n.clone());
                        n
                    }
                    None => loop {
                        let n = format!("v{counter}");
                        counter += 1;
                        if !taken.contains(&n) {
                            taken.insert(n.clone());
                            break n;
                        }
                    },
                };
                objs.push(Obj { name, start: s.start, len: s.width, ty: s.ty, ew: s.width, array: false, agg: false });
            }
            Pin::Agg(it) => {
                let mine: Vec<&Access> = accs
                    .iter()
                    .filter(|a| {
                        let at = if a.dynamic { anchor(a.f, a.k) } else { a.k };
                        at >= it.start && at < it.end
                    })
                    .collect();
                let len = it.end - it.start;
                let words = mine.iter().all(|a| a.width == 4 && (a.k - it.start) % 4 == 0);
                let halves = !mine.is_empty() && mine.iter().all(|a| a.width == 2 && (a.k - it.start) % 2 == 0);
                let loads: Vec<&'static str> = mine.iter().filter(|a| a.load).map(|a| a.ty).collect();
                let (ty, ew) = if it.start % 4 == 0 && len % 4 == 0 && (words || mine.iter().any(|a| a.width == 4)) {
                    ("int", 4)
                } else if halves && it.start % 2 == 0 && len % 2 == 0 {
                    (narrow_type(2, &loads), 2)
                } else {
                    (narrow_type(1, &loads), 1)
                };
                let array = len != ew || mine.iter().any(|a| a.dynamic);
                let base = match it.name.as_deref() {
                    Some(n) => n.to_string(),
                    None if !array => "x".to_string(),
                    None if ew == 1 => "buf".to_string(),
                    None => "arr".to_string(),
                };
                let sep = if it.name.is_some() { "_" } else { "" };
                let name = unique(&base, &mut taken, sep);
                objs.push(Obj { name, start: it.start, len, ty, ew, array, agg: true });
            }
        }
    }
    // 6. The translator must lay the objects out at the original distances; an aggregate
    //    followed by unused bytes grows to cover them (unseen elements or fields).
    for _ in 0..=objs.len() {
        let new = translator_layout(&objs, params);
        let Some(shift) = new.first().zip(objs.first()).map(|(a, o)| a - o.start) else { break };
        let Some(bad) = (1..objs.len()).find(|&i| new[i] - objs[i].start != shift) else {
            return Some(Plan { objs, free });
        };
        let want = objs[bad].start - objs[bad - 1].start;
        let prev = &mut objs[bad - 1];
        if !prev.agg || want <= prev.len || want % prev.ew != 0 {
            return None;
        }
        prev.len = want;
        prev.array = true;
    }
    if objs.is_empty() {
        return Some(Plan { objs, free });
    }
    None
}
