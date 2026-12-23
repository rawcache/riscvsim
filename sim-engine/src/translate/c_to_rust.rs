//! C to Rust.
//!
//! Every value carries the range of numbers it can be. Where the range shows
//! that `+`, `-` or `*` cannot leave its type, the plain operator is
//! written; everywhere else the `wrapping_` method, because plain Rust stops
//! the program there and RISC-V does not. The ranges follow the program:
//! after `while (i < n)` the `i` inside is below the largest int, so
//! `i += 1` stays as it is.

use super::hir::{typed_hir_from_c, HirBinding, HirFunction, HirType, TypedHir};
use super::identifiers::{identifier_map, IdentifierTarget};
use super::{
    printing, ArrayInitProvenance, AssignmentProvenance, ElseForm, Expr, ExprStmtProvenance, Func, FunctionOrigin, IfOrigin, IntTy,
    LValue, LoopKind, ScalarType, Stmt, TranslateError,
};
// Ordered maps: output never depends on hash iteration order.
use std::collections::{BTreeMap as HashMap, BTreeSet as HashSet};
use std::fmt::Write as _;

pub(super) fn translate(source: &str) -> Result<String, TranslateError> {
    let hir = typed_hir_from_c(source)?;
    let translated = Emitter::new(&hir)?.emit()?;
    // Whatever C does not allow is refused here as well.
    super::c_to_asm(source)?;
    Ok(translated)
}

/// The lowest and the highest number a value can be.
type Range = (i128, i128);

/// How tightly the text of a value holds together.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Shape {
    /// `&&` and `||`
    Logic,
    /// Comparisons
    Compare,
    /// Arithmetic, casts and the prefix operators
    Compound,
    /// Names, numbers, calls, indexes and `!x`
    Atom,
}

#[derive(Clone)]
struct Value {
    text: String,
    ty: HirType,
    range: Range,
    shape: Shape,
    /// Only numbers without a type, and the loop variables named here:
    /// Rust needs a type before a method can be called on it.
    loose: Option<Vec<String>>,
    /// A single number as written.
    number: bool,
}

/// What the program looks like at one point: the numbers each variable can
/// be, and the variables that have no value yet.
#[derive(Clone, Default)]
struct State {
    ranges: HashMap<String, Range>,
    unset: HashSet<String>,
    /// No way leads here.
    dead: bool,
}

impl State {
    /// Where two ways come together.
    fn join(self, other: State) -> State {
        if self.dead {
            return other;
        }
        if other.dead {
            return self;
        }
        let ranges = self
            .ranges
            .iter()
            .filter_map(|(name, a)| other.ranges.get(name).map(|b| (name.clone(), (a.0.min(b.0), a.1.max(b.1)))))
            .collect();
        State { ranges, unset: self.unset.union(&other.unset).cloned().collect(), dead: false }
    }
}

/// What has to happen before the next round of a loop.
#[derive(Clone)]
enum Next {
    Nothing,
    /// The step of a `for`.
    Step(Expr),
    /// The condition of a `do`-`while`.
    Until(Expr),
}

struct Loop {
    next: Next,
    breaks: bool,
    continues: bool,
    /// What is known each time the next round begins.
    again: Vec<State>,
}

impl Loop {
    fn new(next: Next) -> Self {
        Self { next, breaks: false, continues: false, again: Vec::new() }
    }
}

struct Emitter<'a> {
    hir: &'a TypedHir,
    parameters: HashMap<String, Vec<HirType>>,
    returns: HashMap<String, HirType>,
    function_names: HashMap<String, String>,
    binding_names: HashMap<String, String>,
    /// The type and, for an array, the size of every name of the function.
    types: HashMap<String, (HirType, Option<usize>)>,
    out: String,
    state: State,
    loops: Vec<Loop>,
    /// For each loop around this point: how far one round can move a
    /// variable that is only added to. `None` when it is also set.
    moves: Vec<HashMap<String, Option<Range>>>,
    /// Loop bodies that are being tried out first.
    trials: usize,
    /// Loop variables that Rust may count as `usize`, used only as indexes.
    counters: HashSet<String>,
    /// Loop variables whose range has no typed number in it.
    loose: HashSet<String>,
    /// Loop variables a method is called on, so their range needs a type.
    typed: HashSet<String>,
    /// Variables that live only in `for` loops which set them first.
    loop_only: HashSet<String>,
    /// Everything the function gives a value to.
    assigned_somewhere: HashSet<String>,
    result: HirType,
    quiet: bool,
    answer: String,
    prints: bool,
}

impl<'a> Emitter<'a> {
    fn new(hir: &'a TypedHir) -> Result<Self, TranslateError> {
        let mut parameters = HashMap::new();
        let mut returns = HashMap::new();
        for function in &hir.ast.funcs {
            let types = function.param_types.iter().map(|t| scalar(*t, function.line)).collect::<Result<Vec<_>, _>>()?;
            if parameters.insert(function.name.clone(), types).is_some() {
                return Err(TranslateError::new(function.line, format!("function '{}' is defined twice", function.name)));
            }
            returns.insert(function.name.clone(), scalar(function.return_type, function.line)?);
        }
        let function_names = identifier_map(hir.ast.funcs.iter().map(|function| function.name.as_str()), IdentifierTarget::Rust);
        let mut used: HashSet<String> = function_names.values().cloned().collect();
        used.extend(hir.functions.iter().flat_map(|f| f.bindings.iter().map(|b| b.name.clone())));
        Ok(Self {
            hir,
            parameters,
            returns,
            function_names,
            binding_names: HashMap::new(),
            types: HashMap::new(),
            out: String::new(),
            state: State::default(),
            loops: Vec::new(),
            moves: Vec::new(),
            trials: 0,
            counters: HashSet::new(),
            loose: HashSet::new(),
            typed: HashSet::new(),
            loop_only: HashSet::new(),
            assigned_somewhere: HashSet::new(),
            result: HirType::I32,
            quiet: false,
            answer: printing::answer_name(&used),
            prints: printing::prints(&hir.ast),
        })
    }

    fn emit(mut self) -> Result<String, TranslateError> {
        self.out.push_str("// Generated by the studyriscv C-to-Rust translator.\n");
        self.out.push_str("// Compilable within the documented safe integer subset.\n\n");
        for (index, function) in self.hir.ast.funcs.iter().enumerate() {
            if function.origin != FunctionOrigin::Explicit {
                return Err(TranslateError::new(
                    function.line,
                    "C-to-Rust requires explicit function definitions; loose top-level statements are not supported",
                ));
            }
            if index > 0 {
                self.out.push('\n');
            }
            self.emit_function(function)?;
        }
        Ok(self.out)
    }

    fn emit_function(&mut self, function: &Func) -> Result<(), TranslateError> {
        self.loops.clear();
        self.moves.clear();
        self.counters.clear();
        self.loose.clear();
        self.typed.clear();
        self.state = State::default();
        self.types.clear();
        let function_hir = self.function_hir(&function.name);
        let mut bindings = HashSet::new();
        for binding in &function_hir.bindings {
            if !bindings.insert(&binding.name) {
                return Err(TranslateError::new(binding.line, format!("binding '{}' is declared twice", binding.name)));
            }
        }
        self.binding_names =
            identifier_map(function_hir.bindings.iter().map(|binding| binding.name.as_str()), IdentifierTarget::Rust);
        for (name, t) in function.params.iter().zip(&function.param_types) {
            self.types.insert(name.clone(), (scalar(*t, function.line)?, None));
        }
        declared(&function.body, &mut self.types)?;
        self.assigned_somewhere = assigned(&function.body);
        let mut starts = HashSet::new();
        loop_starts(&function.body, &mut starts);
        self.loop_only = starts.into_iter().filter(|name| only_in_loops(&function.body, name)).collect();
        self.result = scalar(function.return_type, function.line)?;

        let parameters = function
            .params
            .iter()
            .map(|name| {
                let binding = self.binding(function, name, function.line)?;
                let mutable = if binding.mutable { "mut " } else { "" };
                Ok(format!("{mutable}{}: {}", self.binding_name(name), type_name(self.types[name].0)))
            })
            .collect::<Result<Vec<_>, TranslateError>>()?
            .join(", ");
        let main = printing::RustMain::of(&self.hir.ast, function);
        self.quiet = main == printing::RustMain::Plain;
        let function_name = self.function_name(&function.name);
        let result = if self.quiet || self.result == HirType::Unit { String::new() } else { format!(" -> {}", type_name(self.result)) };
        let _ = writeln!(self.out, "fn {function_name}({parameters}){result} {{");
        let body = match function.body.split_last() {
            // The end of `fn main()` says the same.
            Some((Stmt::Return(..), rest)) if self.quiet => rest,
            _ => &function.body[..],
        };
        self.emit_statements(function, body, 1)?;
        if self.result != HirType::Unit && !statements_always_return(&function.body) {
            // A switch or a loop at the end: every way out of it may well
            // return, which is more than the text shows. Falling off the end
            // gives 0 on RISC-V.
            let hidden = matches!(function.body.last(), Some(Stmt::If(_, _, _, p)) if p.origin == IfOrigin::PlainBlock)
                || matches!(function.body.last(), Some(Stmt::While(..) | Stmt::For(..)));
            if !hidden {
                return Err(TranslateError::new(
                    function.line,
                    format!("function '{}' can fall through without returning an int value", function.name),
                ));
            }
            if !self.state.dead && !self.quiet {
                self.out.push_str("    return 0;\n");
            }
        }
        self.out.push_str("}\n");
        if main == printing::RustMain::Exit {
            self.out.push_str(&printing::exit_main(&function_name));
        }
        Ok(())
    }

    fn emit_statements(&mut self, function: &Func, statements: &[Stmt], depth: usize) -> Result<(), TranslateError> {
        for statement in statements {
            // Rust checks what can never run as well, and so does this; it
            // is only not written down.
            let written = self.out.len();
            let dead = self.state.dead;
            self.emit_statement(function, statement, depth)?;
            if dead {
                self.out.truncate(written);
                self.state.dead = true;
            }
        }
        Ok(())
    }

    /// The statements of a loop, an `if` or a block. What it declares is
    /// gone after it.
    fn emit_statement(&mut self, function: &Func, statement: &Stmt, depth: usize) -> Result<(), TranslateError> {
        let indent = "    ".repeat(depth);
        match statement {
            Stmt::Print(print) => self.emit_print(function, print, &indent),
            Stmt::Decl(name, initial, _, line) => self.emit_declaration(function, name, initial.as_ref(), *line, &indent),
            Stmt::DeclArray(name, size, initial, source, initializer, line) => {
                let set = source.initialized && *initializer != ArrayInitProvenance::Absent;
                self.emit_array(function, name, *size, set.then_some(initial), *line, &indent)
            }
            Stmt::Expr(_, ExprStmtProvenance::Empty) => Ok(()),
            Stmt::Expr(expression, ExprStmtProvenance::Expression) => self.emit_expression(function, expression, &indent),
            Stmt::If(_, body, _, source) if source.origin == IfOrigin::PlainBlock => {
                let _ = writeln!(self.out, "{indent}{{");
                self.emit_statements(function, body, depth + 1)?;
                let _ = writeln!(self.out, "{indent}}}");
                Ok(())
            }
            Stmt::If(condition, body, otherwise, source) => {
                let _ = write!(self.out, "{indent}");
                self.emit_if(function, condition, body, otherwise, source.else_body, depth)
            }
            Stmt::While(condition, body, source) => {
                if source.kind != LoopKind::While {
                    return Err(TranslateError::new(source.line, "internal: C AST contains a non-while loop in a while statement"));
                }
                self.emit_loop(function, Some(condition), body, Next::Nothing, depth)
            }
            Stmt::For(initial, condition, post, body, source) => {
                if source.kind != LoopKind::CFor {
                    return Err(TranslateError::new(source.line, "internal: C AST contains a non-C for loop"));
                }
                self.emit_for(function, initial.as_deref(), condition.as_ref(), post.as_ref(), body, depth)
            }
            Stmt::Return(value, _, line) => self.emit_return(function, value.as_ref(), *line, &indent),
            Stmt::Break(line) => {
                let Some(inner) = self.loops.last_mut() else {
                    return Err(TranslateError::new(*line, "break outside a loop: 'break' only works inside a loop or a switch"));
                };
                inner.breaks |= !self.state.dead;
                let _ = writeln!(self.out, "{indent}break;");
                self.state.dead = true;
                Ok(())
            }
            Stmt::Continue(line) => {
                let Some(inner) = self.loops.last_mut() else {
                    return Err(TranslateError::new(
                        *line,
                        "continue outside a loop: 'continue' only works inside a for, while or do-while loop",
                    ));
                };
                inner.continues |= !self.state.dead;
                let next = inner.next.clone();
                self.emit_next(function, &next, &indent)?;
                let _ = writeln!(self.out, "{indent}continue;");
                if !self.state.dead {
                    let state = self.state.clone();
                    if let Some(inner) = self.loops.last_mut() {
                        inner.again.push(state);
                    }
                }
                self.state.dead = true;
                Ok(())
            }
        }
    }

    #[inline(never)]
    fn emit_print(&mut self, function: &Func, print: &printing::Print, indent: &str) -> Result<(), TranslateError> {
        printing::check_order(print, &self.hir.ast, true)?;
        let mut parts = Vec::new();
        for item in &print.items {
            parts.push(match item {
                printing::Item::Text(text) => printing::Part::Text(text.clone()),
                printing::Item::Value(e, shown) => {
                    let value = self.value(function, e)?;
                    let (value, shown) = match shown {
                        printing::Shown::Unsigned => (self.convert(value, HirType::U32), printing::Shown::Int),
                        printing::Shown::Int | printing::Shown::Natural if matches!(value.ty, HirType::Bool | HirType::U32) => {
                            (self.convert(value, HirType::I32), *shown)
                        }
                        _ => (value, *shown),
                    };
                    printing::Part::Value(settled(value), shown)
                }
            });
        }
        if !parts.is_empty() {
            let line = printing::rust_line(&parts, print.line)?;
            let _ = writeln!(self.out, "{indent}{line}");
        }
        Ok(())
    }

    #[inline(never)]
    fn emit_declaration(&mut self, function: &Func, name: &str, initial: Option<&Expr>, line: usize, indent: &str) -> Result<(), TranslateError> {
        let ty = self.types.get(name).map_or(HirType::I32, |t| t.0);
        if self.loop_only.contains(name) {
            // Each of its loops makes its own.
            return Ok(());
        }
        let text = match initial {
            Some(initial) => {
                let value = self.value_as(function, initial, ty)?;
                self.state.unset.remove(name);
                self.state.ranges.insert(name.to_string(), value.range);
                settled(value)
            }
            None if self.assigned_somewhere.contains(name) => {
                // Nothing reads it before it is set, which `value` checks.
                self.state.ranges.remove(name);
                self.state.unset.insert(name.to_string());
                "0".into()
            }
            None => return Err(no_value(name, line)),
        };
        let mutable = if self.binding(function, name, line)?.mutable || initial.is_none() { "mut " } else { "" };
        let _ = writeln!(self.out, "{indent}let {mutable}{}: {} = {text};", self.binding_name(name), type_name(ty));
        Ok(())
    }

    #[inline(never)]
    fn emit_array(
        &mut self,
        function: &Func,
        name: &str,
        size: usize,
        initial: Option<&Vec<Expr>>,
        line: usize,
        indent: &str,
    ) -> Result<(), TranslateError> {
        let Some(initial) = initial else {
            return Err(TranslateError::new(line, format!("uninitialized array '{name}' cannot be represented in safe Rust")));
        };
        let ty = self.types.get(name).map_or(HirType::I32, |t| t.0);
        let mut values = Vec::new();
        for value in initial {
            values.push(settled(self.value_as(function, value, ty)?));
        }
        values.resize(size, "0".to_string());
        let list = if size > 8 && values.iter().all(|v| v == "0") { format!("[0; {size}]") } else { format!("[{}]", values.join(", ")) };
        let mutable = if self.binding(function, name, line)?.mutable { "mut " } else { "" };
        let _ = writeln!(self.out, "{indent}let {mutable}{}: [{}; {size}] = {list};", self.binding_name(name), type_name(ty));
        Ok(())
    }

    #[inline(never)]
    fn emit_expression(&mut self, function: &Func, expression: &Expr, indent: &str) -> Result<(), TranslateError> {
        if matches!(expression, Expr::Assign(..)) {
            let assignment = self.assignment_statement(function, expression)?;
            let _ = writeln!(self.out, "{indent}{assignment};");
        } else {
            let value = self.value(function, expression)?;
            // Without a call it does nothing, and it was checked just now.
            if has_call(expression) {
                let _ = writeln!(self.out, "{indent}{};", value.text);
            }
        }
        Ok(())
    }

    #[inline(never)]
    fn emit_if(
        &mut self,
        function: &Func,
        condition: &Expr,
        body: &[Stmt],
        otherwise: &[Stmt],
        form: Option<ElseForm>,
        depth: usize,
    ) -> Result<(), TranslateError> {
        let indent = "    ".repeat(depth);
        let text = self.condition(function, condition)?.text;
        let _ = writeln!(self.out, "if {text} {{");
        let before = self.state.clone();
        self.refine(function, condition, true);
        self.emit_statements(function, body, depth + 1)?;
        let after = std::mem::replace(&mut self.state, before);
        self.refine(function, condition, false);
        match otherwise {
            [] => {
                let _ = writeln!(self.out, "{indent}}}");
            }
            [Stmt::If(condition, body, otherwise, source)] if form == Some(ElseForm::ElseIf) && source.origin == IfOrigin::Conditional => {
                let _ = write!(self.out, "{indent}}} else ");
                self.emit_if(function, condition, body, otherwise, source.else_body, depth)?;
            }
            _ => {
                let _ = writeln!(self.out, "{indent}}} else {{");
                self.emit_statements(function, otherwise, depth + 1)?;
                let _ = writeln!(self.out, "{indent}}}");
            }
        }
        let otherwise = std::mem::take(&mut self.state);
        self.state = after.join(otherwise);
        Ok(())
    }

    /// Forget what is known about everything these statements change.
    fn forget(&mut self, names: &HashSet<String>) {
        self.state.ranges.retain(|name, _| !names.contains(name));
    }

    /// Note that a variable moves by this much, or is set.
    fn moved(&mut self, name: &str, by: Option<Range>) {
        if let Some(moves) = self.moves.last_mut() {
            let total = moves.entry(name.to_string()).or_insert(Some((0, 0)));
            *total = total.zip(by).map(|(a, b)| (a.0 + b.0.min(0), a.1 + b.1.max(0)));
        }
    }

    /// A loop that checks its condition first; `None` goes on for ever.
    #[inline(never)]
    fn emit_loop(&mut self, function: &Func, condition: Option<&Expr>, body: &[Stmt], next: Next, depth: usize) -> Result<(), TranslateError> {
        let indent = "    ".repeat(depth);
        let mut changes = assigned(body);
        if let Next::Step(step) = &next {
            assigned_by(step, &mut changes);
        }
        let started = self.never_negative(&changes);
        self.forget(&changes);
        let condition = condition.filter(|c| !matches!(c, Expr::Num(n, _, _) if *n != 0));
        self.keep_positive(function, started, condition, body, &next, depth)?;
        match condition {
            Some(condition) => {
                let text = self.condition(function, condition)?.text;
                let _ = writeln!(self.out, "{indent}while {text} {{");
            }
            None => {
                let _ = writeln!(self.out, "{indent}loop {{");
            }
        }
        let before = self.state.clone();
        if let Some(condition) = condition {
            self.refine(function, condition, true);
        }
        let until = matches!(next, Next::Until(_));
        self.loops.push(Loop::new(next.clone()));
        self.moves.push(HashMap::new());
        let mut result = self.emit_statements(function, body, depth + 1);
        if result.is_ok() && !self.state.dead {
            result = self.emit_next(function, &next, &"    ".repeat(depth + 1));
        }
        let moved = self.moves.pop().unwrap_or_default();
        for name in moved.into_keys() {
            self.moved(&name, None);
        }
        let (ended, skips) = self.loops.pop().map_or((false, false), |l| (l.breaks, l.continues));
        result?;
        let _ = writeln!(self.out, "{indent}}}");
        if until && !ended && !skips {
            // The body ran, and this is where it ended.
            if let Next::Until(condition) = &next {
                self.refine(function, condition, false);
            }
            return Ok(());
        }
        self.state = before;
        if let Some(condition) = condition {
            // After a `break` the condition can still hold.
            if !ended {
                self.refine(function, condition, false);
            }
        } else if !ended && !until {
            self.state.dead = true;
        }
        Ok(())
    }

    /// The ints that change in a loop and are 0 or more when it starts.
    fn never_negative(&self, changes: &HashSet<String>) -> Vec<String> {
        changes
            .iter()
            .filter(|name| self.types.get(*name) == Some(&(HirType::I32, None)))
            .filter(|name| self.state.ranges.get(*name).is_some_and(|range| range.0 >= 0))
            .cloned()
            .collect()
    }

    /// Which of these stay 0 or more: suppose they are when a round begins,
    /// and see whether they still are when the next one does.
    #[inline(never)]
    fn keep_positive(
        &mut self,
        function: &Func,
        mut names: Vec<String>,
        condition: Option<&Expr>,
        body: &[Stmt],
        next: &Next,
        depth: usize,
    ) -> Result<(), TranslateError> {
        if self.trials >= 2 {
            return Ok(());
        }
        for _ in 0..3 {
            if names.is_empty() {
                break;
            }
            let saved = (self.state.clone(), std::mem::take(&mut self.out), self.typed.clone());
            for name in &names {
                self.state.ranges.insert(name.clone(), (0, i32::MAX.into()));
            }
            let supposed = self.state.clone();
            if let Some(condition) = condition {
                self.refine(function, condition, true);
            }
            self.trials += 1;
            self.moves.push(HashMap::new());
            self.loops.push(Loop::new(next.clone()));
            let mut result = self.emit_statements(function, body, depth + 1);
            if result.is_ok() && !self.state.dead {
                result = self.emit_next(function, next, "");
            }
            let mut again = self.loops.pop().map(|l| l.again).unwrap_or_default();
            self.moves.pop();
            self.trials -= 1;
            if !self.state.dead {
                again.push(self.state.clone());
            }
            (self.state, self.out, self.typed) = saved;
            result?;
            let before = names.len();
            names.retain(|name| again.iter().all(|state| state.ranges.get(name).is_some_and(|range| range.0 >= 0)));
            if names.len() == before {
                self.state = supposed;
                break;
            }
        }
        Ok(())
    }

    /// The end of one round, before the condition is looked at again.
    #[inline(never)]
    fn emit_next(&mut self, function: &Func, next: &Next, indent: &str) -> Result<(), TranslateError> {
        match next {
            Next::Nothing => Ok(()),
            Next::Step(step) => self.emit_expression(function, step, indent),
            Next::Until(condition) => {
                let text = match condition {
                    Expr::Num(0, _, _) => None,
                    Expr::Num(..) => return Ok(()),
                    _ => {
                        let condition = self.condition(function, condition)?;
                        Some(self.not(condition).text)
                    }
                };
                let Some(text) = text else {
                    let _ = writeln!(self.out, "{indent}break;");
                    return Ok(());
                };
                let _ = writeln!(self.out, "{indent}if {text} {{");
                let _ = writeln!(self.out, "{indent}    break;");
                let _ = writeln!(self.out, "{indent}}}");
                Ok(())
            }
        }
    }

    #[inline(never)]
    fn emit_for(
        &mut self,
        function: &Func,
        initial: Option<&Stmt>,
        condition: Option<&Expr>,
        post: Option<&Expr>,
        body: &[Stmt],
        depth: usize,
    ) -> Result<(), TranslateError> {
        let indent = "    ".repeat(depth);
        // `do { } while (condition);` arrives as a `for` with a flag.
        if let (Some(Stmt::Decl(first, _, _, _)), Some(Expr::Binary("||", _, condition, _))) = (initial, condition) {
            if first.starts_with("__do_first") {
                return self.emit_loop(function, None, body, Next::Until((**condition).clone()), depth);
            }
        }
        let own = match initial {
            Some(Stmt::Decl(name, Some(start), _, line)) => Some((name.as_str(), start, *line)),
            Some(Stmt::Expr(Expr::Assign(target, start, AssignmentProvenance::Simple, line), _)) => match &**target {
                LValue::Var(name, _) if self.loop_only.contains(name) => Some((name.as_str(), &**start, *line)),
                _ => None,
            },
            _ => None,
        };
        if let Some((name, start, _)) = own {
            if let Some((end, inclusive)) = self.range(function, name, start, condition, post, body)? {
                return self.emit_range(function, name, start, end, inclusive, body, depth);
            }
        }
        let next = post.map_or(Next::Nothing, |post| Next::Step(post.clone()));
        let block = match (own, initial) {
            (Some((name, start, line)), _) if self.loop_only.contains(name) => {
                // The next loop with this name makes it again.
                let _ = writeln!(self.out, "{indent}{{");
                self.loop_only.remove(name);
                let result = self.emit_declaration(function, name, Some(start), line, &"    ".repeat(depth + 1));
                self.loop_only.insert(name.to_string());
                result?;
                true
            }
            (_, Some(initial)) => {
                self.emit_statement(function, initial, depth)?;
                false
            }
            _ => false,
        };
        self.emit_loop(function, condition, body, next, depth + usize::from(block))?;
        if block {
            let _ = writeln!(self.out, "{indent}}}");
        }
        Ok(())
    }

    /// The end of the Rust range that counts like this loop does, and
    /// whether the end belongs to it. The variable must be an `int` that goes
    /// up by one and that only the loop changes, and the end must stay the
    /// same. With `<=` it must also be below the largest int, where the C
    /// loop never ends.
    #[inline(never)]
    fn range<'e>(
        &mut self,
        function: &Func,
        name: &str,
        start: &Expr,
        condition: Option<&'e Expr>,
        post: Option<&Expr>,
        body: &[Stmt],
    ) -> Result<Option<(&'e Expr, bool)>, TranslateError> {
        let Some(Expr::Binary(operator @ ("<" | "<="), left, end, _)) = condition else { return Ok(None) };
        let counts = matches!(&**left, Expr::Var(var, _) if var == name)
            && matches!(post, Some(Expr::Assign(target, value, source, _))
                if matches!(&**target, LValue::Var(var, _) if var == name)
                    && matches!(&**value, Expr::Num(1, _, _))
                    && matches!(source, AssignmentProvenance::Compound("+") | AssignmentProvenance::PrefixIncrement | AssignmentProvenance::PostfixIncrement));
        let changes = assigned(body);
        let mut mentioned = HashSet::new();
        collect_variables(end, &mut mentioned);
        if !counts
            || self.types.get(name) != Some(&(HirType::I32, None))
            || changes.contains(name)
            || has_call(end)
            || has_call(start) && self.prints
            || mentioned.contains(name)
            || mentioned.iter().any(|m| changes.contains(m))
        {
            return Ok(None);
        }
        let end_value = self.value(function, end)?;
        let end_value = if end_value.ty.is_small() || end_value.ty == HirType::Bool { self.convert(end_value, HirType::I32) } else { end_value };
        let inclusive = *operator == "<=";
        if end_value.ty != HirType::I32 || inclusive && end_value.range.1 >= i128::from(i32::MAX) {
            return Ok(None);
        }
        Ok(Some((&**end, inclusive)))
    }

    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    fn emit_range(
        &mut self,
        function: &Func,
        name: &str,
        start: &Expr,
        end: &Expr,
        inclusive: bool,
        body: &[Stmt],
        depth: usize,
    ) -> Result<(), TranslateError> {
        let indent = "    ".repeat(depth);
        let from = self.value(function, start)?;
        let from = self.convert(from, HirType::I32);
        let to = self.value(function, end)?;
        let to = self.convert(to, HirType::I32);
        let dots = if inclusive { "..=" } else { ".." };
        let changes = assigned(body);
        let started: Vec<(String, Range)> = changes.iter().filter_map(|n| self.state.ranges.get(n).map(|r| (n.clone(), *r))).collect();
        self.forget(&changes);
        let loose = from.loose.is_some() && to.loose.is_some();
        // Only numbers in the range, and only used as an index: a usize.
        let counter = from.number && to.number && from.range.0 >= 0 && only_index(body, name);
        let last = if inclusive { to.range.1 } else { to.range.1 - 1 };
        let rounds = (last - from.range.0 + 1).max(0);
        let around = |state: &mut State| {
            state.unset.remove(name);
            state.ranges.insert(name.to_string(), (from.range.0, last.max(from.range.0)));
        };
        if !started.is_empty() && self.trials < 3 {
            // Try the body to see how far each round moves the sums in it.
            // When all rounds together stay within an int, so does each.
            let saved = (self.state.clone(), std::mem::take(&mut self.out), self.typed.clone());
            around(&mut self.state);
            self.trials += 1;
            self.moves.push(HashMap::new());
            self.loops.push(Loop::new(Next::Nothing));
            let result = self.emit_statements(function, body, depth + 1);
            self.loops.pop();
            let moves = self.moves.pop().unwrap_or_default();
            self.trials -= 1;
            (self.state, self.out, self.typed) = saved;
            result?;
            for (variable, range) in started {
                if let Some(Some(by)) = moves.get(&variable) {
                    let range = (range.0 + rounds * by.0, range.1 + rounds * by.1);
                    if within(range, full(HirType::I32)) {
                        self.state.ranges.insert(variable, range);
                    }
                }
            }
        }
        let before = self.state.clone();
        around(&mut self.state);
        if loose {
            self.loose.insert(name.to_string());
        }
        if counter {
            self.counters.insert(name.to_string());
        }
        self.loops.push(Loop::new(Next::Nothing));
        self.moves.push(HashMap::new());
        // What the body does decides how the first number is written.
        let written = std::mem::take(&mut self.out);
        let result = self.emit_statements(function, body, depth + 1);
        let body = std::mem::replace(&mut self.out, written);
        for (variable, by) in self.moves.pop().unwrap_or_default() {
            self.moved(&variable, by.map(|by| (by.0 * rounds, by.1 * rounds)));
        }
        self.loops.pop();
        self.loose.remove(name);
        self.counters.remove(name);
        result?;
        let from = match &from.loose {
            Some(others) if self.typed.remove(name) => {
                self.typed.extend(others.iter().cloned());
                match (from.number, others.is_empty()) {
                    (true, _) => with_type(&from),
                    (false, true) => format!("({}) as i32", from.text),
                    (false, false) => format!("({})", from.text),
                }
            }
            _ if from.shape >= Shape::Compound => from.text,
            _ => format!("({})", from.text),
        };
        let _ = writeln!(self.out, "{indent}for {} in {from}{dots}{} {{", self.binding_name(name), to.text);
        self.out.push_str(&body);
        let _ = writeln!(self.out, "{indent}}}");
        self.state = before;
        Ok(())
    }

    #[inline(never)]
    fn emit_return(&mut self, function: &Func, value: Option<&Expr>, line: usize, indent: &str) -> Result<(), TranslateError> {
        let text = match value {
            _ if self.quiet => String::new(),
            None if self.result == HirType::Unit => String::new(),
            None => return Err(TranslateError::new(line, "bare return in an int function cannot be represented in safe Rust")),
            Some(value) => {
                format!(" {}", settled(self.value_as(function, value, self.result)?))
            }
        };
        let _ = writeln!(self.out, "{indent}return{text};");
        self.state.dead = true;
        Ok(())
    }

    // -- values --------------------------------------------------------------

    /// A value that goes where a `ty` belongs.
    fn value_as(&mut self, function: &Func, expression: &Expr, ty: HirType) -> Result<Value, TranslateError> {
        if let (Some(n), Some(_)) = (above_int(expression), ty.limits()) {
            return Ok(number(wrapped(n, ty), ty));
        }
        let value = self.value(function, expression)?;
        Ok(self.convert(value, ty))
    }

    // This calls itself for every nested expression. Each kind has a function
    // of its own, so that no level needs the stack of all of them.
    fn value(&mut self, function: &Func, expression: &Expr) -> Result<Value, TranslateError> {
        match expression {
            Expr::Call(name, arguments, line) => self.call(function, name, arguments, *line),
            _ => self.other_value(function, expression),
        }
    }

    #[inline(never)]
    fn other_value(&mut self, function: &Func, expression: &Expr) -> Result<Value, TranslateError> {
        match expression {
            Expr::Num(value, ty, line) => {
                let ty = scalar(*ty, *line)?;
                let range = i128::from(*value);
                let (low, high) = full(ty);
                if range < low || range > high {
                    return Err(too_large(range, *line));
                }
                Ok(number(range, ty))
            }
            Expr::Var(name, line) => self.variable(function, name, *line),
            Expr::Index(name, index, line) => {
                self.array_binding(function, name, *line)?;
                let index = self.array_index(function, name, index)?;
                let ty = self.types[name].0;
                Ok(atom(format!("{}[{index}]", self.binding_name(name)), ty))
            }
            Expr::Unary(operator, value, line) => self.unary(function, operator, value, *line),
            Expr::Binary(operator @ ("&&" | "||"), left, right, _) => {
                let left = self.condition(function, left)?;
                // The right side only runs when the left side let it.
                let right = self.condition(function, right)?;
                let text = |v: &Value| if v.shape > Shape::Logic { v.text.clone() } else { format!("({})", v.text) };
                Ok(truth(format!("{} {operator} {}", text(&left), text(&right)), Shape::Logic))
            }
            Expr::Binary(operator @ ("==" | "!=" | "<" | "<=" | ">" | ">="), left, right, _) => {
                self.compare(function, operator, left, right)
            }
            Expr::Binary(operator, left, right, line) => {
                let left = self.value(function, left)?;
                let right = self.value(function, right)?;
                Ok(self.arithmetic(operator, left, right, *line)?.0)
            }
            Expr::Assign(_, _, _, line) => Err(TranslateError::new(
                *line,
                "value-producing assignment cannot be represented in the safe Rust subset; use assignment as its own statement",
            )),
            Expr::Call(..) => self.value(function, expression),
        }
    }

    #[inline(never)]
    fn variable(&mut self, function: &Func, name: &str, line: usize) -> Result<Value, TranslateError> {
        self.scalar_binding(function, name, line)?;
        if self.state.unset.contains(name) && !self.state.dead {
            return Err(no_value(name, line));
        }
        let ty = self.types[name].0;
        let mut value = atom(self.binding_name(name), ty);
        if let Some(range) = self.state.ranges.get(name) {
            value.range = *range;
        }
        if self.loose.contains(name) {
            value.loose = Some(vec![name.to_string()]);
        }
        Ok(value)
    }

    #[inline(never)]
    fn argument(&mut self, function: &Func, expression: &Expr, ty: HirType) -> Result<String, TranslateError> {
        match self.value(function, expression) {
            Ok(value) => Ok(self.converted_text(value, ty)),
            Err(_) if above_int(expression).is_some() => self.value_as(function, expression, ty).map(settled),
            Err(error) => Err(error),
        }
    }

    #[inline(never)]
    fn converted_text(&mut self, value: Value, ty: HirType) -> String {
        settled(self.convert(value, ty))
    }

    #[inline(never)]
    fn wrong_arguments(name: &str, wanted: usize, found: usize, line: usize) -> TranslateError {
        TranslateError::new(line, format!("function '{name}' expects {wanted} arguments, found {found}"))
    }

    #[inline(never)]
    fn call_text(&self, name: &str, texts: &[String]) -> Value {
        atom(format!("{}({})", self.function_name(name), texts.join(", ")), self.returns[name])
    }

    #[inline(never)]
    fn call(&mut self, function: &Func, name: &str, arguments: &[Expr], line: usize) -> Result<Value, TranslateError> {
        let types = self
            .parameters
            .get(name)
            .cloned()
            .ok_or_else(|| TranslateError::new(line, format!("call to undefined function '{name}'")))?;
        if arguments.len() != types.len() {
            return Err(Self::wrong_arguments(name, types.len(), arguments.len(), line));
        }
        let mut texts = Vec::new();
        for (argument, ty) in arguments.iter().zip(types) {
            texts.push(self.argument(function, argument, ty)?);
        }
        Ok(self.call_text(name, &texts))
    }

    #[inline(never)]
    fn unary(&mut self, function: &Func, operator: &'static str, inner: &Expr, line: usize) -> Result<Value, TranslateError> {
        if operator.starts_with("sizeof") {
            return self.size_of(function, operator, inner, line);
        }
        if let Some(to) = super::cast_target(operator) {
            return match scalar(to, line)? {
                HirType::Unit => Err(TranslateError::new(line, "unsupported: a cast to void has no counterpart in Rust")),
                to => self.value_as(function, inner, to),
            };
        }
        if operator == "!" {
            let condition = self.condition(function, inner)?;
            return Ok(self.not(condition));
        }
        let value = self.value(function, inner)?;
        let value = self.promoted(value);
        let (low, high) = value.range;
        let (from, to) = full(value.ty);
        match operator {
            "+" => Ok(value),
            "~" => {
                let range = if value.ty == HirType::U32 { (to - high, to - low) } else { (-1 - high, -1 - low) };
                Ok(Value { text: format!("!{}", operand(&value)), range, shape: Shape::Compound, number: false, ..value })
            }
            "-" if value.number => {
                let result = wrapped(-low, value.ty);
                Ok(number(result, value.ty))
            }
            "-" if value.ty == HirType::I32 && -high >= from && -low <= to => {
                Ok(Value { text: format!("-{}", operand(&value)), range: (-high, -low), shape: Shape::Compound, number: false, ..value })
            }
            "-" => {
                let text = format!("{}.wrapping_neg()", self.receiver(&value));
                Ok(atom(text, value.ty))
            }
            _ => Err(TranslateError::new(line, "unsupported unary expression in C-to-Rust translation")),
        }
    }

    /// The size of a type is the same on RV32 and RV64, or it is refused.
    #[inline(never)]
    fn size_of(&mut self, function: &Func, operator: &str, inner: &Expr, line: usize) -> Result<Value, TranslateError> {
        let bytes = |ty: HirType| match ty {
            HirType::I8 | HirType::U8 | HirType::Char => 1,
            HirType::I16 | HirType::U16 => 2,
            _ => 4,
        };
        let size = match operator.strip_prefix("sizeof(").and_then(|name| name.strip_suffix(')')) {
            Some(name) => bytes(scalar(super::c_int_type(name).unwrap_or(ScalarType::I32), line)?),
            None => match inner {
                Expr::Var(name, _) if self.types.get(name).is_some_and(|t| t.1.is_some()) => {
                    let (ty, size) = self.types[name];
                    bytes(ty) * size.unwrap_or(1) as i128
                }
                // C does not work the value out, so nothing of it is kept.
                _ => {
                    let state = self.state.clone();
                    self.state.unset.clear();
                    let value = self.value(function, inner);
                    self.state = state;
                    match value?.ty {
                        HirType::Bool => 4,
                        HirType::Unit => return Err(TranslateError::new(line, "sizeof needs a value, and this has none")),
                        ty => bytes(ty),
                    }
                }
            },
        };
        Ok(number(size, HirType::U32))
    }

    #[inline(never)]
    fn compare(&mut self, function: &Func, operator: &str, left: &Expr, right: &Expr) -> Result<Value, TranslateError> {
        let wide = (above_int(left), above_int(right));
        let line = expression_line(right);
        let (left, right) = match (above_int(left), above_int(right)) {
            (Some(n), None) => (number(n, HirType::U32), self.value(function, right)?),
            (None, Some(n)) => (self.value(function, left)?, number(n, HirType::U32)),
            _ => (self.value(function, left)?, self.value(function, right)?),
        };
        // Without the u it is a long long, and only next to an unsigned int
        // does that make no difference.
        for (side, value, other) in [(wide.0, &left, &right), (wide.1, &right, &left)] {
            if side.is_some() && other.ty != HirType::U32 {
                return Err(too_large(value.range.0, line));
            }
        }
        let same = left.ty == right.ty && (left.ty != HirType::Bool || matches!(operator, "==" | "!="));
        let (left, right) = if same && left.ty != HirType::Unit {
            (left, right)
        } else if left.ty.is_small() && right.number && within(right.range, full(left.ty)) {
            let ty = left.ty;
            (left, Value { ty, ..right })
        } else if right.ty.is_small() && left.number && within(left.range, full(right.ty)) {
            let ty = right.ty;
            (Value { ty, ..left }, right)
        } else {
            let ty = common(&left, &right);
            (self.convert(left, ty), self.convert(right, ty))
        };
        let (a, b) = sides(&left, &right);
        Ok(truth(format!("{a} {operator} {b}"), Shape::Compare))
    }

    /// The value, and whether it is the plain operator between the two.
    #[inline(never)]
    fn arithmetic(&mut self, operator: &str, left: Value, right: Value, line: usize) -> Result<(Value, bool), TranslateError> {
        if left.ty == HirType::Unit || right.ty == HirType::Unit {
            return Err(TranslateError::new(line, "a function without a result cannot be part of a calculation"));
        }
        if matches!(operator, "<<" | ">>") {
            return Ok(self.shift(operator, left, right));
        }
        let ty = common(&left, &right);
        let (left, right) = (self.convert(left, ty), self.convert(right, ty));
        let (a, b) = (left.range, right.range);
        let bounds = full(ty);
        let most = |v: i128| (v + 1).max(1).unsigned_abs().next_power_of_two() as i128 - 1;
        let positive = a.0 >= 0 && b.0 >= 0;
        let (method, range) = match operator {
            "+" => ("add", (a.0 + b.0, a.1 + b.1)),
            "-" => ("sub", (a.0 - b.1, a.1 - b.0)),
            "*" => {
                let all = [a.0 * b.0, a.0 * b.1, a.1 * b.0, a.1 * b.1];
                ("mul", (*all.iter().min().unwrap_or(&0), *all.iter().max().unwrap_or(&0)))
            }
            "/" | "%" if b == (0, 0) => {
                return Err(TranslateError::new(line, "unsupported: this divides by 0, which stops a Rust program"));
            }
            "/" => (
                "div",
                match (a.0 >= 0, b.0 > 0) {
                    (true, true) => (a.0 / b.1, a.1 / b.0),
                    (false, true) => ((a.0 / b.0).min(0), (a.1 / b.0).max(0)),
                    (true, false) => (-a.1, a.1),
                    // The smallest int by -1.
                    (false, false) if a.0 == bounds.0 && b.0 <= -1 && b.1 >= -1 => (bounds.0, bounds.1 + 1),
                    _ => bounds,
                },
            ),
            "%" => {
                let below = b.0.abs().max(b.1.abs()) - 1;
                let range = (if a.0 >= 0 { 0 } else { a.0.max(-below) }, if a.1 <= 0 { 0 } else { a.1.min(below) });
                ("rem", if a.0 == bounds.0 && b.0 <= -1 && b.1 >= -1 && ty == HirType::I32 { (range.0, bounds.1 + 1) } else { range })
            }
            "&" => (
                "",
                match (a.0 >= 0, b.0 >= 0) {
                    (true, true) => (0, a.1.min(b.1)),
                    (true, false) => (0, a.1),
                    (false, true) => (0, b.1),
                    _ => bounds,
                },
            ),
            "|" | "^" if positive => ("", (0, most(a.1.max(b.1)))),
            "|" | "^" => ("", bounds),
            _ => return Err(TranslateError::new(line, format!("unsupported operator '{operator}' in C-to-Rust translation"))),
        };
        let plain = within(range, bounds);
        if !plain && left.loose.is_some() && a.0 == a.1 && b.0 == b.1 {
            // Two known numbers: Rust would not compile the overflow.
            let exact = if range.0 == range.1 { range.0 } else { bounds.0 };
            return Ok((number(if operator == "%" { 0 } else { wrapped(exact, ty) }, ty), false));
        }
        if !plain {
            let text = format!("{}.wrapping_{method}({})", self.receiver(&left), settled(right));
            return Ok((atom(text, ty), false));
        }
        let (x, y) = sides(&left, &right);
        let loose = match (left.loose, right.loose) {
            (Some(mut a), Some(b)) => {
                a.extend(b);
                Some(a)
            }
            _ => None,
        };
        Ok((Value { text: format!("{x} {operator} {y}"), ty, range, shape: Shape::Compound, loose, number: false }, true))
    }

    #[inline(never)]
    fn shift(&mut self, operator: &str, left: Value, right: Value) -> (Value, bool) {
        let left = self.promoted(left);
        let right = if right.ty == HirType::Bool { self.convert(right, HirType::I32) } else { right };
        let (a, b, bounds) = (left.range, right.range, full(left.ty));
        let known = b.0 >= 0 && b.1 < 32;
        let range = match (operator, known) {
            ("<<", true) if a.0 >= 0 && a.1 << b.1 <= bounds.1 => (a.0 << b.0, a.1 << b.1),
            (">>", true) if a.0 >= 0 => (a.0 >> b.1, a.1 >> b.0),
            (">>", _) => (a.0.min(0), a.1.max(0)),
            _ => bounds,
        };
        if known {
            let text = format!("{} {operator} {}", operand(&left), operand(&Value { text: settled(right.clone()), ..right }));
            return (Value { text, range, shape: Shape::Compound, number: false, ..left }, true);
        }
        let method = if operator == "<<" { "shl" } else { "shr" };
        // RISC-V looks at the low five bits of the count, and so does this.
        let count = settled(self.convert(right, HirType::U32));
        let text = format!("{}.wrapping_{method}({count})", self.receiver(&left));
        (Value { range, ..atom(text, left.ty) }, false)
    }

    /// The text a method can be called on.
    fn receiver(&mut self, value: &Value) -> String {
        match &value.loose {
            Some(_) if value.number => {
                let text = with_type(value);
                if value.range.0 < 0 { format!("({text})") } else { text }
            }
            // Numbers only, and known: write the result.
            Some(names) if names.is_empty() && value.range.0 == value.range.1 => {
                self.receiver(&number(value.range.0, value.ty))
            }
            Some(names) if names.is_empty() => format!("({} as {})", operand(value), type_name(value.ty)),
            Some(names) => {
                self.typed.extend(names.iter().cloned());
                operand(value)
            }
            None => operand(value),
        }
    }

    /// Whatever is smaller than an int becomes one in a calculation.
    fn promoted(&mut self, value: Value) -> Value {
        if value.ty == HirType::Bool || value.ty.is_small() {
            self.convert(value, HirType::I32)
        } else {
            value
        }
    }

    fn convert(&mut self, value: Value, to: HirType) -> Value {
        if value.ty == to || value.ty == HirType::Unit || to == HirType::Unit {
            return value;
        }
        if value.loose.as_ref().is_some_and(Vec::is_empty) && value.range.0 == value.range.1 && to != HirType::Bool {
            return number(wrapped(value.range.0, to), to);
        }
        if to == HirType::Bool {
            return match &value.loose {
                Some(names) if names.is_empty() && value.range.0 == value.range.1 => truth((value.range.0 != 0).to_string(), Shape::Atom),
                _ => truth(format!("{} != 0", operand(&value)), Shape::Compare),
            };
        }
        let range = if within(value.range, full(to)) { value.range } else { full(to) };
        Value { text: format!("{} as {}", operand(&value), type_name(to)), ty: to, range, shape: Shape::Compound, loose: None, number: false }
    }

    fn condition(&mut self, function: &Func, expression: &Expr) -> Result<Value, TranslateError> {
        let value = self.value(function, expression)?;
        if value.ty == HirType::Unit {
            return Err(TranslateError::new(expression_line(expression), "a function without a result cannot be a condition"));
        }
        Ok(self.convert(value, HirType::Bool))
    }

    fn not(&mut self, value: Value) -> Value {
        match value.text.as_str() {
            "true" => truth("false".into(), Shape::Atom),
            "false" => truth("true".into(), Shape::Atom),
            _ => truth(format!("!{}", operand(&value)), Shape::Atom),
        }
    }

    // -- assignments ---------------------------------------------------------

    #[inline(never)]
    fn assignment_statement(&mut self, function: &Func, expression: &Expr) -> Result<String, TranslateError> {
        let Expr::Assign(target, value, source, line) = expression else {
            return Err(TranslateError::new(expression_line(expression), "internal: expected assignment statement"));
        };
        let operator = match source {
            AssignmentProvenance::Simple => None,
            AssignmentProvenance::Compound(operator) => Some(*operator),
            AssignmentProvenance::PrefixIncrement | AssignmentProvenance::PostfixIncrement => Some("+"),
            AssignmentProvenance::PrefixDecrement | AssignmentProvenance::PostfixDecrement => Some("-"),
        };
        if let LValue::Index(_, index, _) = &**target {
            if self.prints && has_call(index) && (operator.is_some() || has_call(value)) {
                return Err(TranslateError::new(
                    *line,
                    "unsupported: this calls a function inside an array index, and Rust may print in another order; put the index in a variable first",
                ));
            }
        }
        let old = match (&**target, operator) {
            (LValue::Var(name, line), Some(_)) => Some(self.variable(function, name, *line)?),
            _ => None,
        };
        let (text, ty) = self.lvalue(function, target)?;
        let value = match operator {
            None => self.value_as(function, value, ty)?,
            Some(_) => self.value(function, value)?,
        };
        if value.ty == HirType::Unit {
            return Err(TranslateError::new(*line, "a function without a result cannot be assigned"));
        }
        let by = match operator {
            Some("+") if ty == HirType::I32 && value.ty != HirType::U32 => Some(value.range),
            Some("-") if ty == HirType::I32 && value.ty != HirType::U32 => Some((-value.range.1, -value.range.0)),
            _ => None,
        };
        let old = old.unwrap_or_else(|| atom(text.clone(), ty));
        let (statement, range) = match operator {
            None => {
                let value = self.convert(value, ty);
                (format!("{text} = {}", settled(value.clone())), value.range)
            }
            // The low bits of these depend on nothing but low bits.
            Some(operator @ ("+" | "-" | "*" | "&" | "|" | "^")) if ty.is_small() || ty == HirType::I32 && value.ty == HirType::U32 => {
                let value = settled(self.convert(value, ty));
                let method = match operator {
                    "+" => "add",
                    "-" => "sub",
                    "*" => "mul",
                    _ => "",
                };
                if method.is_empty() {
                    (format!("{text} {operator}= {value}"), full(ty))
                } else {
                    (format!("{text} = {text}.wrapping_{method}({value})"), full(ty))
                }
            }
            Some(operator) => {
                let same = ty == HirType::I32 || ty == HirType::U32;
                let shift = matches!(operator, "<<" | ">>");
                let value = if shift { self.promoted(value) } else { value };
                let right = settled(if shift || value.ty == ty { value.clone() } else { self.convert(value.clone(), ty) });
                let (result, plain) = self.arithmetic(operator, old, value, *line)?;
                if plain && same && result.ty == ty {
                    (format!("{text} {operator}= {right}"), result.range)
                } else {
                    let result = self.convert(result, ty);
                    (format!("{text} = {}", settled(result.clone())), result.range)
                }
            }
        };
        if let LValue::Var(name, _) = &**target {
            self.state.unset.remove(name);
            self.state.ranges.insert(name.clone(), range);
            self.moved(name, by);
        }
        Ok(statement)
    }

    fn lvalue(&mut self, function: &Func, target: &LValue) -> Result<(String, HirType), TranslateError> {
        match target {
            LValue::Var(name, line) => {
                let binding = self.scalar_binding(function, name, *line)?;
                if !binding.mutable {
                    return Err(TranslateError::new(*line, format!("assignment target '{name}' was not inferred mutable")));
                }
                Ok((self.binding_name(name), self.types[name].0))
            }
            LValue::Deref(_, line) => Err(super::memory_feature_error(*line, "C", "Rust")),
            LValue::Index(name, index, line) => {
                let binding = self.array_binding(function, name, *line)?;
                if !binding.mutable {
                    return Err(TranslateError::new(*line, format!("assignment target array '{name}' was not inferred mutable")));
                }
                let index = self.array_index(function, name, index)?;
                Ok((format!("{}[{index}]", self.binding_name(name)), self.types[name].0))
            }
        }
    }

    #[inline(never)]
    fn array_index(&mut self, function: &Func, array: &str, index: &Expr) -> Result<String, TranslateError> {
        let line = expression_line(index);
        let value = self.value(function, index)?;
        let value = if value.ty == HirType::Bool { self.convert(value, HirType::I32) } else { value };
        let size = self.types[array].1.unwrap_or(0) as i128;
        if !self.state.dead && (value.range.1 < 0 || value.range.0 >= size) {
            return Err(TranslateError::new(
                line,
                format!("array indexes outside the array cannot be represented in safe Rust; '{array}' has {size} elements, 0 to {}", size - 1),
            ));
        }
        if value.number {
            return Ok(value.range.0.to_string());
        }
        if matches!(index, Expr::Var(name, _) if self.counters.contains(name)) {
            return Ok(value.text);
        }
        Ok(format!("{} as usize", operand(&value)))
    }

    // -- what a condition says ----------------------------------------------

    /// Narrow the ranges to what holds when `condition` is `truth`.
    #[inline(never)]
    fn refine(&mut self, function: &Func, condition: &Expr, truth: bool) {
        match condition {
            Expr::Unary("!", inner, _) => self.refine(function, inner, !truth),
            Expr::Binary("&&", a, b, _) if truth => {
                self.refine(function, a, true);
                self.refine(function, b, true);
            }
            Expr::Binary("||", a, b, _) if !truth => {
                self.refine(function, a, false);
                self.refine(function, b, false);
            }
            Expr::Binary(operator @ ("==" | "!=" | "<" | "<=" | ">" | ">="), a, b, _) => {
                let turned = match *operator {
                    "<" => ">",
                    "<=" => ">=",
                    ">" => "<",
                    ">=" => "<=",
                    same => same,
                };
                self.refine_side(function, operator, a, b, truth);
                self.refine_side(function, turned, b, a, truth);
            }
            _ => {}
        }
    }

    fn refine_side(&mut self, function: &Func, operator: &str, side: &Expr, other: &Expr, truth: bool) {
        let Expr::Var(name, _) = side else { return };
        let (Ok(value), Ok(other)) = (self.value(function, side), self.value(function, other)) else { return };
        // Both numbers must arrive in the comparison as they are.
        let ty = common(&value, &other);
        if !within(value.range, full(ty)) || !within(other.range, full(ty)) {
            return;
        }
        let (mut low, mut high) = value.range;
        let (from, to) = other.range;
        match (operator, truth) {
            ("<", true) | (">=", false) => high = high.min(to - 1),
            ("<=", true) | (">", false) => high = high.min(to),
            (">", true) | ("<=", false) => low = low.max(from + 1),
            (">=", true) | ("<", false) => low = low.max(from),
            ("==", true) | ("!=", false) => (low, high) = (low.max(from), high.min(to)),
            _ if from == to => {
                low += i128::from(low == from);
                high -= i128::from(high == from);
            }
            _ => {}
        }
        // Otherwise this way is never taken, and the old range still holds.
        if low <= high {
            self.state.ranges.insert(name.clone(), (low, high));
        }
    }

    // -- names ---------------------------------------------------------------

    fn scalar_binding(&self, function: &Func, name: &str, line: usize) -> Result<&HirBinding, TranslateError> {
        let binding = self.binding(function, name, line)?;
        if binding.array_len.is_some() {
            return Err(TranslateError::new(line, format!("'{name}' is an array and can only be used with an index")));
        }
        Ok(binding)
    }

    fn array_binding(&self, function: &Func, name: &str, line: usize) -> Result<&HirBinding, TranslateError> {
        let binding = self.binding(function, name, line)?;
        if binding.array_len.is_none() {
            return Err(TranslateError::new(line, format!("'{name}' is not an array")));
        }
        Ok(binding)
    }

    fn binding(&self, function: &Func, name: &str, line: usize) -> Result<&HirBinding, TranslateError> {
        self.function_hir(&function.name)
            .bindings
            .iter()
            .find(|binding| binding.name == name)
            .ok_or_else(|| TranslateError::new(line, format!("binding '{name}' is not declared")))
    }

    fn function_hir(&self, name: &str) -> &'a HirFunction {
        self.hir.functions.iter().find(|function| function.name == name).expect("HIR function must match AST")
    }

    fn function_name(&self, name: &str) -> String {
        let exits = name == "main"
            && self.hir.ast.funcs.iter().any(|f| printing::RustMain::of(&self.hir.ast, f) == printing::RustMain::Exit);
        if exits {
            return self.answer.clone();
        }
        self.function_names.get(name).cloned().unwrap_or_else(|| name.to_string())
    }

    fn binding_name(&self, name: &str) -> String {
        self.binding_names.get(name).cloned().unwrap_or_else(|| name.to_string())
    }
}

/// The Rust type of a C type that is the same on RV32 and RV64.
fn scalar(t: ScalarType, line: usize) -> Result<HirType, TranslateError> {
    Ok(match t {
        ScalarType::I32 => HirType::I32,
        ScalarType::Bool => HirType::Bool,
        ScalarType::Unit => HirType::Unit,
        ScalarType::Byte | ScalarType::Int(IntTy { bits: 8, signed: false }) => HirType::U8,
        ScalarType::Int(IntTy { bits: 8, signed: true }) => HirType::I8,
        ScalarType::Int(IntTy { bits: 16, signed: true }) => HirType::I16,
        ScalarType::Int(IntTy { bits: 16, signed: false }) => HirType::U16,
        ScalarType::Int(IntTy { bits: 32, signed: false }) => HirType::U32,
        other => {
            return Err(TranslateError::new(
                line,
                format!(
                    "unsupported: the type '{}' can be compiled to RISC-V assembly, but translating it from C to Rust is not supported yet; use int",
                    super::c_type_keyword(other)
                ),
            ))
        }
    })
}

fn type_name(ty: HirType) -> &'static str {
    match ty {
        HirType::I32 => "i32",
        HirType::U32 => "u32",
        HirType::I16 => "i16",
        HirType::U16 => "u16",
        HirType::I8 => "i8",
        HirType::U8 => "u8",
        HirType::Bool => "bool",
        HirType::Char => "char",
        HirType::Unit => "()",
    }
}

fn full(ty: HirType) -> Range {
    ty.limits().map_or((0, 1), |(low, high)| (low.into(), high.into()))
}

fn within(inner: Range, outer: Range) -> bool {
    inner.0 >= outer.0 && inner.1 <= outer.1
}

/// The number that is left when only the bits of `ty` are kept.
fn wrapped(n: i128, ty: HirType) -> i128 {
    let (low, high) = full(ty);
    (n - low).rem_euclid(high - low + 1) + low
}

/// The type C calculates in.
fn common(left: &Value, right: &Value) -> HirType {
    if left.ty == HirType::U32 || right.ty == HirType::U32 {
        HirType::U32
    } else {
        HirType::I32
    }
}

fn number(n: i128, ty: HirType) -> Value {
    // An unsigned number says so: Rust reads one without a type as an i32.
    let text = if ty == HirType::U32 { format!("{n}u32") } else { n.to_string() };
    Value { text, ty, range: (n, n), shape: if n < 0 { Shape::Compound } else { Shape::Atom }, loose: Some(Vec::new()), number: true }
}

/// A number above the largest int, written without a `u`.
fn above_int(expression: &Expr) -> Option<i128> {
    match expression {
        Expr::Num(n, ScalarType::I32, _) if *n > i64::from(i32::MAX) && *n <= i64::from(u32::MAX) => Some((*n).into()),
        _ => None,
    }
}

fn too_large(n: i128, line: usize) -> TranslateError {
    TranslateError::new(line, format!("unsupported: {n} is too large for an int, and what C makes of it here has no counterpart in Rust; write {n}u for an unsigned int"))
}

fn with_type(value: &Value) -> String {
    format!("{}{}", value.range.0, type_name(value.ty))
}

fn atom(text: String, ty: HirType) -> Value {
    Value { text, ty, range: full(ty), shape: Shape::Atom, loose: None, number: false }
}

fn truth(text: String, shape: Shape) -> Value {
    Value { text, ty: HirType::Bool, range: (0, 1), shape, loose: None, number: false }
}

/// A value where Rust already knows the type: a number needs none.
fn settled(value: Value) -> String {
    if value.number && value.range.1 <= i128::from(i32::MAX) {
        value.range.0.to_string()
    } else {
        value.text
    }
}

fn operand(value: &Value) -> String {
    if value.shape == Shape::Atom {
        value.text.clone()
    } else {
        format!("({})", value.text)
    }
}

/// Both sides of an operator. A number next to a value with a type takes it.
fn sides(left: &Value, right: &Value) -> (String, String) {
    let side = |value: &Value, other: &Value| {
        if other.loose.is_none() && value.number {
            operand(&Value { text: settled(value.clone()), ..value.clone() })
        } else {
            operand(value)
        }
    };
    (side(left, right), side(right, left))
}

fn no_value(name: &str, line: usize) -> TranslateError {
    TranslateError::new(line, format!("uninitialized local '{name}' cannot be represented in safe Rust"))
}

/// The types of everything a function declares.
fn declared(statements: &[Stmt], types: &mut HashMap<String, (HirType, Option<usize>)>) -> Result<(), TranslateError> {
    for statement in statements {
        match statement {
            Stmt::Decl(name, _, source, line) => {
                types.insert(name.clone(), (scalar(source.declared_type.unwrap_or(ScalarType::I32), *line)?, None));
            }
            Stmt::DeclArray(name, size, _, source, _, line) => {
                types.insert(name.clone(), (scalar(source.declared_type.unwrap_or(ScalarType::I32), *line)?, Some(*size)));
            }
            Stmt::If(_, a, b, _) => {
                declared(a, types)?;
                declared(b, types)?;
            }
            Stmt::While(_, body, _) => declared(body, types)?,
            Stmt::For(initial, _, _, body, _) => {
                if let Some(initial) = initial {
                    declared(std::slice::from_ref(initial), types)?;
                }
                declared(body, types)?;
            }
            _ => {}
        }
    }
    Ok(())
}

fn statements_always_return(statements: &[Stmt]) -> bool {
    statements.iter().any(statement_always_returns)
}

fn statement_always_returns(statement: &Stmt) -> bool {
    match statement {
        Stmt::Return(Some(_), _, _) => true,
        Stmt::If(_, body, _, source) if source.origin == IfOrigin::PlainBlock => statements_always_return(body),
        Stmt::If(_, body, otherwise, _) => {
            !otherwise.is_empty() && statements_always_return(body) && statements_always_return(otherwise)
        }
        _ => false,
    }
}

/// Calls `visit` with every expression of these statements, from the outside
/// in, and with what is assigned to.
fn each_expression(statements: &[Stmt], visit: &mut dyn FnMut(&Expr)) {
    for statement in statements {
        match statement {
            Stmt::Decl(_, initial, _, _) => {
                if let Some(e) = initial {
                    visit(e);
                }
            }
            Stmt::DeclArray(_, _, initial, _, _, _) => initial.iter().for_each(&mut *visit),
            Stmt::Expr(e, _) | Stmt::Return(Some(e), _, _) => visit(e),
            Stmt::If(condition, a, b, _) => {
                visit(condition);
                each_expression(a, visit);
                each_expression(b, visit);
            }
            Stmt::While(condition, body, _) => {
                visit(condition);
                each_expression(body, visit);
            }
            Stmt::For(initial, condition, post, body, _) => {
                if let Some(initial) = initial {
                    each_expression(std::slice::from_ref(initial), visit);
                }
                condition.iter().chain(post).for_each(&mut *visit);
                each_expression(body, visit);
            }
            Stmt::Print(print) => print.values().for_each(&mut *visit),
            Stmt::Return(None, _, _) | Stmt::Break(_) | Stmt::Continue(_) => {}
        }
    }
}

/// Everything these statements give a value to, or declare.
fn assigned(statements: &[Stmt]) -> HashSet<String> {
    let mut names = HashSet::new();
    each_expression(statements, &mut |e| assigned_by(e, &mut names));
    // Declared without a value is not a value.
    let mut set = HashSet::new();
    first_values(statements, &mut set);
    names.extend(set);
    names
}

fn first_values(statements: &[Stmt], names: &mut HashSet<String>) {
    for statement in statements {
        match statement {
            Stmt::Decl(name, Some(_), _, _) | Stmt::DeclArray(name, ..) => {
                names.insert(name.clone());
            }
            Stmt::If(_, a, b, _) => {
                first_values(a, names);
                first_values(b, names);
            }
            Stmt::While(_, body, _) => first_values(body, names),
            Stmt::For(initial, _, _, body, _) => {
                if let Some(initial) = initial {
                    first_values(std::slice::from_ref(initial), names);
                }
                first_values(body, names);
            }
            _ => {}
        }
    }
}

/// The variables a `for` sets first, without declaring them.
fn loop_starts(statements: &[Stmt], names: &mut HashSet<String>) {
    for statement in statements {
        match statement {
            Stmt::If(_, a, b, _) => {
                loop_starts(a, names);
                loop_starts(b, names);
            }
            Stmt::While(_, body, _) => loop_starts(body, names),
            Stmt::For(initial, _, _, body, _) => {
                if let Some(Stmt::Expr(Expr::Assign(target, _, _, _), _)) = initial.as_deref() {
                    if let LValue::Var(name, _) = &**target {
                        names.insert(name.clone());
                    }
                }
                loop_starts(body, names);
            }
            _ => {}
        }
    }
}

fn assigned_by(expression: &Expr, names: &mut HashSet<String>) {
    match expression {
        Expr::Assign(target, value, _, _) => {
            match &**target {
                LValue::Var(name, _) => {
                    names.insert(name.clone());
                }
                LValue::Index(name, index, _) => {
                    names.insert(name.clone());
                    assigned_by(index, names);
                }
                LValue::Deref(inner, _) => assigned_by(inner, names),
            }
            assigned_by(value, names);
        }
        Expr::Index(_, inner, _) | Expr::Unary(_, inner, _) => assigned_by(inner, names),
        Expr::Binary(_, a, b, _) => {
            assigned_by(a, names);
            assigned_by(b, names);
        }
        Expr::Call(_, arguments, _) => arguments.iter().for_each(|a| assigned_by(a, names)),
        Expr::Num(..) | Expr::Var(..) => {}
    }
}

fn collect_variables(expression: &Expr, output: &mut HashSet<String>) {
    match expression {
        Expr::Var(name, _) => {
            output.insert(name.clone());
        }
        Expr::Index(name, index, _) => {
            output.insert(name.clone());
            collect_variables(index, output);
        }
        Expr::Unary(_, value, _) => collect_variables(value, output),
        Expr::Binary(_, left, right, _) => {
            collect_variables(left, output);
            collect_variables(right, output);
        }
        Expr::Assign(target, value, _, _) => {
            match &**target {
                LValue::Var(name, _) => {
                    output.insert(name.clone());
                }
                LValue::Index(name, index, _) => {
                    output.insert(name.clone());
                    collect_variables(index, output);
                }
                LValue::Deref(inner, _) => collect_variables(inner, output),
            }
            collect_variables(value, output);
        }
        Expr::Call(_, arguments, _) => arguments.iter().for_each(|a| collect_variables(a, output)),
        Expr::Num(..) => {}
    }
}

fn mentions(expression: &Expr, name: &str) -> bool {
    let mut names = HashSet::new();
    collect_variables(expression, &mut names);
    names.contains(name)
}

fn has_call(expression: &Expr) -> bool {
    match expression {
        Expr::Call(..) => true,
        Expr::Index(_, inner, _) | Expr::Unary(_, inner, _) => has_call(inner),
        Expr::Binary(_, a, b, _) => has_call(a) || has_call(b),
        Expr::Assign(target, value, _, _) => {
            has_call(value) || matches!(&**target, LValue::Index(_, i, _) | LValue::Deref(i, _) if has_call(i))
        }
        Expr::Num(..) | Expr::Var(..) => false,
    }
}

/// Is `name` only declared, and otherwise only used by `for` loops that
/// start by setting it? Then nothing sees it between them.
fn only_in_loops(statements: &[Stmt], name: &str) -> bool {
    fn free(statements: &[Stmt], name: &str, declared: &mut bool) -> bool {
        let clear = |e: &Expr| !mentions(e, name);
        statements.iter().all(|s| match s {
            // What it starts with is not read either.
            Stmt::Decl(n, initial, _, _) if n == name => {
                *declared = true;
                initial.iter().all(|e| clear(e) && !has_call(e))
            }
            Stmt::Decl(n, initial, _, _) => n != name && initial.iter().all(clear),
            Stmt::DeclArray(n, _, initial, _, _, _) => n != name && initial.iter().all(clear),
            Stmt::Expr(e, _) | Stmt::Return(Some(e), _, _) => clear(e),
            Stmt::If(c, a, b, _) => clear(c) && free(a, name, declared) && free(b, name, declared),
            Stmt::While(c, body, _) => clear(c) && free(body, name, declared),
            Stmt::For(Some(initial), c, p, body, _) => match &**initial {
                Stmt::Expr(Expr::Assign(target, start, AssignmentProvenance::Simple, _), _)
                    if matches!(&**target, LValue::Var(n, _) if n == name) =>
                {
                    let mut inside = HashSet::new();
                    loop_starts(body, &mut inside);
                    clear(start) && !inside.contains(name)
                }
                other => free(std::slice::from_ref(other), name, declared) && c.iter().chain(p).all(clear) && free(body, name, declared),
            },
            Stmt::For(None, c, p, body, _) => c.iter().chain(p).all(clear) && free(body, name, declared),
            Stmt::Print(print) => print.values().all(clear),
            Stmt::Return(None, _, _) | Stmt::Break(_) | Stmt::Continue(_) => true,
        })
    }
    let mut declared = false;
    free(statements, name, &mut declared) && declared
}

/// Is `name` only ever an index as it is, `a[name]`?
fn only_index(statements: &[Stmt], name: &str) -> bool {
    fn fine(e: &Expr, name: &str) -> bool {
        let index = |i: &Expr| matches!(i, Expr::Var(n, _) if n == name) || fine(i, name);
        match e {
            Expr::Var(n, _) => n != name,
            Expr::Num(..) => true,
            Expr::Index(_, i, _) => index(i),
            Expr::Unary(_, v, _) => fine(v, name),
            Expr::Binary(_, a, b, _) => fine(a, name) && fine(b, name),
            Expr::Call(_, arguments, _) => arguments.iter().all(|a| fine(a, name)),
            Expr::Assign(target, value, _, _) => {
                fine(value, name)
                    && match &**target {
                        LValue::Var(n, _) => n != name,
                        LValue::Index(_, i, _) => index(i),
                        LValue::Deref(i, _) => fine(i, name),
                    }
            }
        }
    }
    let (mut all, mut used) = (true, false);
    each_expression(statements, &mut |e| {
        all &= fine(e, name);
        used |= mentions(e, name);
    });
    all && used
}

fn expression_line(expression: &Expr) -> usize {
    match expression {
        Expr::Var(_, line) | Expr::Index(_, _, line) | Expr::Call(_, _, line) => *line,
        Expr::Num(_, _, line) | Expr::Unary(_, _, line) | Expr::Binary(_, _, _, line) | Expr::Assign(_, _, _, line) => *line,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{assemble, c_to_asm, rust_to_asm, Pipeline};

    fn run_assembly(assembly: &str) -> i32 {
        let program = assemble(assembly).unwrap_or_else(|error| {
            panic!("generated assembly did not assemble: {error:?}\n{assembly}")
        });
        let mut pipeline = Pipeline::new(program);
        assert!(pipeline.run(1_000_000), "program did not halt:\n{assembly}");
        let snapshot = pipeline.snapshot();
        let halt = snapshot.halt.expect("program has no halt state");
        assert_eq!(halt.kind, "complete", "program trapped: {}", halt.message);
        snapshot.registers[10] as i32
    }

    fn run_c(source: &str) -> i32 {
        run_assembly(&c_to_asm(source).expect("C source did not compile"))
    }

    fn run_rust(source: &str) -> i32 {
        run_assembly(&rust_to_asm(source).expect("translated Rust did not compile"))
    }

    fn assert_round_trip(source: &str) -> String {
        let translated = translate(source).expect("C-to-Rust translation failed");
        super::super::parse_rust_unit(&translated).unwrap_or_else(|error| {
            panic!(
                "translated Rust did not reparse at line {}: {}\n{translated}",
                error.line, error.message
            )
        });
        assert_eq!(run_rust(&translated), run_c(source), "{translated}");
        translated
    }

    fn assert_rejected(source: &str, line: usize, reason: &str) {
        let error = translate(source).expect_err("translation unexpectedly succeeded");
        assert_eq!(error.line, line, "wrong source line: {error:?}");
        assert!(
            error.message.contains(reason),
            "missing reason '{reason}' in: {}",
            error.message
        );
    }

    #[test]
    fn c_to_rust_initialized_scalars_arithmetic_and_bitwise_execute_equivalently() {
        let translated = assert_round_trip(
            "int main() {
                int left = 21;
                int right = 6;
                int value = ((left + right) * 2 - 4) / 5;
                return (value << 2) ^ (~right & 7);
            }",
        );
        assert!(translated.contains("let left: i32 = 21;"));
        assert!(translated.contains("(!right)"));
    }

    #[test]
    fn c_to_rust_renames_rust_keyword_identifiers_and_executes_equivalently() {
        let translated = assert_round_trip(
            "int loop(int mut) {
                 int __riscvsim_mut = mut + 1;
                 int type = __riscvsim_mut + 1;
                 return type;
             }
             int main() {
                 int match = 5;
                 int fn[2] = {loop(match), 3};
                 fn[1] = fn[0] + 1;
                 return fn[1];
             }",
        );
        for invalid in [
            "fn loop(",
            "mut mut:",
            "let type:",
            "let match:",
            "let mut fn:",
        ] {
            assert!(!translated.contains(invalid), "{translated}");
        }
        assert!(translated.contains("__riscvsim_mut_1"), "{translated}");
    }

    #[test]
    fn c_to_rust_truthy_and_boolean_conditions_execute_equivalently() {
        assert_round_trip(
            "int main() {
                int value = 7;
                if (value && !(value < 3 || value == 9)) { return 11; }
                return 2;
            }",
        );
    }

    #[test]
    fn c_to_rust_statement_assignments_and_mutability_execute_equivalently() {
        let translated = assert_round_trip(
            "int adjust(int value) {
                value += 3;
                value *= 2;
                value--;
                ++value;
                return value;
            }
            int main() { return adjust(4); }",
        );
        assert!(translated.contains("fn adjust(mut value: i32)"));
        // Any int can come in, so these must be able to wrap.
        assert!(translated.contains("value = value.wrapping_add(3);"));
        assert!(translated.contains("value = value.wrapping_sub(1);"));
    }

    #[test]
    fn c_to_rust_partial_and_empty_array_initializers_execute_equivalently() {
        let translated = assert_round_trip(
            "int main() {
                int values[4] = {3, 5};
                int zeros[2] = {};
                values[3] = 7;
                return values[0] + values[1] + values[2] + values[3] + zeros[1];
            }",
        );
        assert!(translated.contains("[3, 5, 0, 0]"));
        assert!(translated.contains("[0, 0]"));
    }

    #[test]
    fn c_to_rust_canonical_range_and_iterator_index_execute_equivalently() {
        let translated = assert_round_trip(
            "int main() {
                int values[5] = {1, 2, 3, 4, 5};
                int total = 0;
                for (int i = 0; i < 5; i++) { total += values[i]; }
                return total;
            }",
        );
        assert!(translated.contains("for i in 0..5"));
        assert!(translated.contains("values[i]"));
    }

    #[test]
    fn c_to_rust_canonical_range_with_immutable_bound_executes_equivalently() {
        assert_round_trip(
            "int main() {
                int end = 6;
                int total = 0;
                for (int i = 2; i < end; i += 1) { total += i; }
                return total;
            }",
        );
    }

    #[test]
    fn c_to_rust_nested_canonical_ranges_execute_equivalently() {
        assert_round_trip(
            "int main() {
                int total = 0;
                for (int row = 0; row < 3; row++) {
                    for (int column = 0; column < 4; ++column) {
                        total += row + column;
                    }
                }
                return total;
            }",
        );
    }

    #[test]
    fn c_to_rust_while_break_and_continue_execute_equivalently() {
        assert_round_trip(
            "int main() {
                int value = 0;
                int total = 0;
                while (value < 9) {
                    value++;
                    if (value == 2) { continue; }
                    if (value == 6) { break; }
                    total += value;
                }
                return total;
            }",
        );
    }

    #[test]
    fn c_to_rust_forward_calls_and_recursion_execute_equivalently() {
        let translated = assert_round_trip(
            "int factorial(int value);
             int main() { return factorial(5); }
             int factorial(int value) {
                 if (value <= 1) { return 1; }
                 return value * factorial(value - 1);
             }",
        );
        assert!(translated.contains("fn factorial(value: i32) -> i32"));
    }

    #[test]
    fn c_to_rust_plain_blocks_and_empty_statements_execute_equivalently() {
        assert_round_trip(
            "int main() {
                int value = 2;
                { value += 5; }
                return value;
            }",
        );
    }

    #[test]
    fn c_to_rust_if_else_complete_returns_execute_equivalently() {
        assert_round_trip(
            "int choose(int value) {
                if (value < 0) { return -1; } else { return value + 1; }
            }
            int main() { return choose(4); }",
        );
    }

    #[test]
    fn c_to_rust_function_call_statement_executes_equivalently() {
        assert_round_trip(
            "int identity(int value) { return value; }
             int main() { identity(4); return identity(8); }",
        );
    }

    #[test]
    fn c_to_rust_negative_literal_index_is_rejected() {
        assert_rejected(
            "int main() { int values[2] = {1, 2}; return values[-1]; }",
            1,
            "array indexes",
        );
    }

    #[test]
    fn c_to_rust_uninitialized_scalar_is_rejected() {
        assert_rejected(
            "int main() {\nint value;\nreturn 0;\n}",
            2,
            "uninitialized local 'value'",
        );
    }

    #[test]
    fn c_to_rust_uninitialized_array_is_rejected() {
        assert_rejected(
            "int main() {\nint values[2];\nreturn 0;\n}",
            2,
            "uninitialized array 'values'",
        );
    }

    #[test]
    fn c_to_rust_returned_assignment_value_is_rejected() {
        assert_rejected(
            "int main() { int value = 0;\nreturn value = 4;\n}",
            2,
            "value-producing assignment",
        );
    }

    #[test]
    fn c_to_rust_chained_assignment_value_is_rejected() {
        assert_rejected(
            "int main() { int left = 0; int right = 0;\nleft = right = 5;\nreturn left; }",
            2,
            "value-producing assignment",
        );
    }

    #[test]
    fn c_to_rust_assignment_condition_is_rejected() {
        assert_rejected(
            "int main() { int value = 0;\nif (value = 3) { return value; }\nreturn 0; }",
            2,
            "value-producing assignment",
        );
    }

    #[test]
    fn c_to_rust_loop_up_to_and_with_the_end_becomes_an_inclusive_range() {
        let translated = assert_round_trip(
            "int main() { int total = 0;\nfor (int i = 0; i <= 3; i++) { total += i; }\nreturn total; }",
        );
        assert!(translated.contains("for i in 0..=3 {"), "{translated}");
    }

    #[test]
    fn c_to_rust_loop_with_another_step_becomes_while() {
        let translated = assert_round_trip(
            "int main() { int total = 0;\nfor (int i = 0; i < 6; i += 2) { if (i == 2) { continue; } total += i; }\nreturn total; }",
        );
        assert!(translated.contains("while i < 6 {"), "{translated}");
        assert!(translated.contains("i += 2;\n            continue;"), "{translated}");
    }

    #[test]
    fn c_to_rust_loop_with_a_variable_from_before_becomes_a_range_when_only_loops_use_it() {
        let translated = assert_round_trip(
            "int main() { int i = 0; int total = 0;\nfor (i = 0; i < 3; i++) { total += i; }\nreturn total; }",
        );
        assert!(translated.contains("for i in 0..3 {"), "{translated}");
        let translated = assert_round_trip(
            "int main() { int i = 0; int total = 0;\nfor (i = 0; i < 3; i++) { total += i; }\nreturn total + i; }",
        );
        assert!(translated.contains("while i < 3 {"), "{translated}");
    }

    #[test]
    fn c_to_rust_loop_whose_end_changes_becomes_while() {
        let translated = assert_round_trip(
            "int main() { int end = 4; int total = 0;\nfor (int i = 0; i < end; i++) { end -= 1; total += i; }\nreturn total; }",
        );
        assert!(translated.contains("while i < end {"), "{translated}");
    }

    #[test]
    fn c_to_rust_loop_that_calls_for_its_end_becomes_while() {
        let translated = assert_round_trip(
            "int bound() { return 4; }\nint main() { int total = 0;\nfor (int i = 0; i < bound(); i++) { total += i; }\nreturn total; }",
        );
        assert!(translated.contains("while i < bound() {"), "{translated}");
    }

    #[test]
    fn c_to_rust_array_index_that_is_a_variable_becomes_usize() {
        let translated = assert_round_trip(
            "int main() { int values[2] = {4, 7}; int index = 1;\nreturn values[index];\n}",
        );
        assert!(translated.contains("values[index as usize]"), "{translated}");
        assert_rejected("int main() { int values[2] = {4, 7};\nreturn values[2];\n}", 2, "array indexes outside the array");
    }

    #[test]
    fn c_to_rust_comparison_used_as_a_number_becomes_one() {
        let translated = assert_round_trip(
            "int main() {\nreturn (3 < 4) + 5;\n}",
        );
        assert!(translated.contains("((3 < 4) as i32) + 5"), "{translated}");
    }

    #[test]
    fn c_to_rust_logical_result_used_as_a_number_becomes_one() {
        let translated = assert_round_trip(
            "int main() { int value = 1;\nreturn value && 3;\n}",
        );
        assert!(translated.contains("as i32"), "{translated}");
    }

    #[test]
    fn c_to_rust_loop_that_changes_its_own_variable_becomes_while() {
        let translated = assert_round_trip(
            "int main() { int total = 0;\nfor (int i = 0; i < 4; i++) { i += 1; total += i; }\nreturn total; }",
        );
        assert!(translated.contains("while i < 4 {"), "{translated}");
    }

    #[test]
    fn c_to_rust_range_iterator_used_after_loop_is_rejected() {
        assert_rejected(
            "int main() {\nfor (int i = 0; i < 2; i++) { }\nreturn i;\n}",
            3,
            "'i' is not visible here",
        );
    }

    #[test]
    fn c_to_rust_loop_that_compares_with_itself_becomes_while() {
        let translated = assert_round_trip(
            "int main() {\nfor (int i = 0; i < i; i++) { }\nreturn 0;\n}",
        );
        assert!(translated.contains("while i < i {"), "{translated}");
    }

    #[test]
    fn c_to_rust_bare_return_is_rejected() {
        assert_rejected("int main() {\nreturn;\n}", 2, "'main' must return a value");
    }

    #[test]
    fn c_to_rust_fallthrough_function_is_rejected() {
        assert_rejected(
            "int main() { int value = 3; value += 2; }",
            1,
            "can fall through",
        );
    }

    #[test]
    fn c_to_rust_synthetic_main_is_rejected() {
        assert_rejected(
            "int value = 3; return value;",
            1,
            "explicit function definitions",
        );
    }

    #[test]
    fn c_to_rust_break_outside_loop_is_rejected() {
        assert_rejected("int main() {\nbreak;\nreturn 0; }", 2, "break outside");
    }

    #[test]
    fn c_to_rust_continue_outside_loop_is_rejected() {
        assert_rejected(
            "int main() {\ncontinue;\nreturn 0; }",
            2,
            "continue outside",
        );
    }

    #[test]
    fn c_to_rust_array_used_as_scalar_is_rejected() {
        assert_rejected(
            "int main() { int values[2] = {1, 2};\nreturn values;\n}",
            2,
            "array and can only be used with an index",
        );
    }

    #[test]
    fn c_to_rust_scalar_used_as_array_is_rejected() {
        assert_rejected(
            "int main() { int value = 2;\nreturn value[0];\n}",
            2,
            "is not an array",
        );
    }

    #[test]
    fn c_to_rust_undefined_function_is_rejected() {
        assert_rejected(
            "int main() {\nreturn missing(3);\n}",
            2,
            "undefined function 'missing'",
        );
    }

    #[test]
    fn c_to_rust_wrong_function_arity_is_rejected() {
        assert_rejected(
            "int identity(int value) { return value; }\nint main() {\nreturn identity(1, 2);\n}",
            3,
            "expects 1 arguments, found 2",
        );
    }

    #[test]
    fn c_to_rust_duplicate_function_is_rejected() {
        assert_rejected(
            "int main() { return 1; }\nint main() { return 2; }",
            2,
            "defined twice",
        );
    }

    #[test]
    fn c_to_rust_duplicate_binding_is_rejected() {
        assert_rejected(
            "int main() { int value = 1;\nint value = 2;\nreturn value; }",
            2,
            "'value' is already declared in this block (on line 1)",
        );
    }

    #[test]
    fn c_to_rust_sums_that_stay_small_keep_the_plain_operator() {
        let translated = assert_round_trip(
            "int main() { int total = 0; int all = 0;\nfor (int i = 1; i <= 10; i++) { for (int j = 0; j < i; j++) { total += i * j; all++; } total -= 3; }\nreturn total + all; }",
        );
        assert!(translated.contains("total += i * j;") && translated.contains("all += 1;"), "{translated}");
        assert!(translated.contains("return total + all;"), "{translated}");
        // The same sum over more rounds, or from another start, can overflow.
        let translated = assert_round_trip(
            "int main() { int total = 2147483000;\nfor (int i = 0; i < 100; i++) { total += i; }\nreturn total; }",
        );
        assert!(translated.contains("total = total.wrapping_add(i);") && translated.contains("for i in 0..100"), "{translated}");
        let translated = assert_round_trip(
            "int main() { int total = 0;\nfor (int i = 0; i < 9; i++) { total += i; if (i == 5) { total = 2147483647; } }\nreturn total; }",
        );
        assert!(translated.contains("total = total.wrapping_add(i);"), "{translated}");
    }

    #[test]
    fn c_to_rust_numbers_with_a_method_get_a_type() {
        let translated = assert_round_trip(
            "int twice(int x) { return 5 - x; }\nint main() { int t = 0;\nfor (int i = 0; i < 4; i++) { t = t ^ (i * twice(i)); }\nreturn t; }",
        );
        assert!(translated.contains("5i32.wrapping_sub(x)") && translated.contains("in 0i32..4"), "{translated}");
    }

    #[test]
    fn c_to_rust_main_ends_the_program_with_its_answer() {
        let translated = assert_round_trip("int main() { return 42; }");
        assert!(translated.contains("fn answer() -> i32 {\n    return 42;\n}\n\nfn main() {\n    std::process::exit(answer());\n}\n"), "{translated}");
        let translated = assert_round_trip("int answer() { return 1; }\nint main() { return answer(); }");
        assert!(translated.contains("std::process::exit(main_answer());"), "{translated}");
        let translated = assert_round_trip("int main() { int x = 1; if (x) { return 0; } return 0; }");
        assert!(translated.contains("fn main() {") && !translated.contains("exit"), "{translated}");
    }

    #[test]
    fn c_to_rust_unsigned_types_wrap_like_c() {
        let translated = assert_round_trip(
            "unsigned int mix(unsigned int a, unsigned char b) { b += 100; a = a * 31 + b; return a >> 3; }\nint main() { unsigned char c = 200; return mix(4000000000u, c) + (c > 100); }",
        );
        assert!(translated.contains("fn mix(mut a: u32, mut b: u8) -> u32"), "{translated}");
        assert!(translated.contains("b = b.wrapping_add(100);"), "{translated}");
    }

    #[test]
    fn c_to_rust_loop_up_to_the_largest_int_is_no_range() {
        let translated = translate("int f(int n) { int t = 0; for (int i = 0; i <= n; i++) { t ^= i; } return t; }\nint main() { return f(5); }").unwrap();
        assert!(translated.contains("while i <= n {") && translated.contains("i = i.wrapping_add(1);"), "{translated}");
        let translated = translate("int f(int n) { int t = 0; if (n > 100) { return 0; } for (int i = 0; i <= n; i++) { t ^= i; } return t; }\nint main() { return f(5); }").unwrap();
        assert!(translated.contains("for i in 0..=n {"), "{translated}");
    }

    #[test]
    fn c_to_rust_local_read_before_it_is_set_is_rejected() {
        assert_rejected("int main() {\nint x;\nint y = 1;\nif (y) { x = 2; }\nreturn x;\n}", 5, "uninitialized local 'x'");
        assert_round_trip("int main() { int x; int y = 1; if (y) { x = 2; } else { x = 3; } return x; }");
    }

    #[test]
    fn c_to_rust_numbers_that_stay_positive_keep_the_plain_remainder() {
        let translated = assert_round_trip(
            "int main() { int a = 48; int b = 18;\nwhile (b != 0) { int t = b; b = a % b; a = t; }\nreturn a; }",
        );
        assert!(translated.contains("b = a % b;"), "{translated}");
        // One way through the loop makes it negative.
        let translated = assert_round_trip(
            "int main() { int a = 48; int b = 18; int n = 0;\nwhile (b != 0) { int t = b; b = a % b; a = t; n++; if (n == 1) { a = -a; continue; } }\nreturn a; }",
        );
        assert!(translated.contains("b = a.wrapping_rem(b);"), "{translated}");
    }
}
