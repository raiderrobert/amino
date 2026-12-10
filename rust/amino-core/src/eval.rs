//! Evaluation (SPEC.md §9): outcomes are a value, unknown, or error, combined by three-valued logic extended to
//! error.

use std::borrow::Cow;
use std::cell::RefCell;
use std::cmp::Ordering;
use std::sync::Arc;

use crate::expr::check::{CustomSignature, Selected, resolve_field};
use crate::expr::ops::Op;
use crate::expr::parse::{Kind, Node};
use crate::record::{Record, lit_value};
use crate::schema::Schema;
use crate::types::{Prim, Ty};
use crate::value::{Value, compare, equal};

/// A function implementation: receives one argument per parameter (`None` for an optional parameter whose argument
/// is missing or omitted) and returns a value, `None` for null, or an error message.
pub type FunctionImpl = Arc<dyn Fn(&[Option<Value>]) -> Result<Option<Value>, String> + Send + Sync>;

/// A custom operator implementation: receives one value per operand and returns a value or an error message.
pub type OperatorImpl = Arc<dyn Fn(&[Value]) -> Result<Value, String> + Send + Sync>;

/// The outcome of an expression for one record (SPEC.md §9.1, §9.7).
#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    Value(Value),
    /// A value the expression needs is missing.
    Unknown,
    /// An evaluation error decided the outcome; reported with the code `evaluation`. The message is not normative.
    Error(String),
}

impl Outcome {
    /// Whether the outcome is true: the only outcome that matches (SPEC.md §9.8).
    pub fn is_true(&self) -> bool {
        matches!(self, Outcome::Value(Value::Bool(true)))
    }
}

/// How one application in a chain combines its operands.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Step {
    And,
    Or,
    Custom(usize),
}

/// A checked expression lowered for evaluation.
#[derive(Clone, Debug)]
pub(crate) enum Ir {
    Const(Value),
    Field(Box<[usize]>),
    Call(usize, Vec<Ir>),
    Not(Box<Ir>),
    /// `first step[0] operands[0] step[1] operands[1] …`, grouped from the left.
    LeftChain(Box<Ir>, Vec<(Step, Ir)>),
    /// `operands[0] steps[0] operands[1] …`, grouped from the right.
    RightChain(Vec<Ir>, Vec<Step>),
    Cmp(Op, Box<Ir>, Box<Ir>),
    In(bool, Box<Ir>, Vec<Value>),
    Contains(Box<Ir>, Box<Ir>),
    Presence(bool, Box<Ir>),
    Custom(usize, Vec<Ir>),
}

impl Drop for Ir {
    /// Drops the tree with a loop, so that dropping never recurses as deep as the tree.
    fn drop(&mut self) {
        let mut pending: Vec<Ir> = Vec::new();
        self.take_children(&mut pending);
        while let Some(mut ir) = pending.pop() {
            ir.take_children(&mut pending);
        }
    }
}

impl Ir {
    fn take_children(&mut self, out: &mut Vec<Ir>) {
        let leaf = || Ir::Const(Value::Bool(false));
        match self {
            Ir::Const(_) | Ir::Field(_) => {}
            Ir::Call(_, args) | Ir::Custom(_, args) | Ir::RightChain(args, _) => out.append(args),
            Ir::Not(x) | Ir::Presence(_, x) | Ir::In(_, x, _) => out.push(std::mem::replace(&mut **x, leaf())),
            Ir::LeftChain(first, rest) => {
                out.push(std::mem::replace(&mut **first, leaf()));
                out.extend(rest.drain(..).map(|(_, ir)| ir));
            }
            Ir::Cmp(_, l, r) | Ir::Contains(l, r) => {
                out.push(std::mem::replace(&mut **l, leaf()));
                out.push(std::mem::replace(&mut **r, leaf()));
            }
        }
    }
}

fn step(selected: Selected) -> Step {
    match selected {
        Selected::Builtin(Op::And) => Step::And,
        Selected::Builtin(Op::Or) => Step::Or,
        Selected::Custom(c) => Step::Custom(c),
        Selected::Builtin(_) => unreachable!("only and and or are associative built-in operators"),
    }
}

/// Lowers a parse tree that has passed type checking, with the definitions the check selected, in the post-order
/// the check visited them.
pub(crate) fn lower(schema: &Schema, n: &Node, selections: &mut impl Iterator<Item = Selected>) -> Ir {
    crate::stack::guard(|| lower_inner(schema, n, selections))
}

fn lower_inner(schema: &Schema, n: &Node, selections: &mut impl Iterator<Item = Selected>) -> Ir {
    match &n.kind {
        Kind::Lit(l) => Ir::Const(lit_value(l)),
        Kind::Field(segments) => {
            Ir::Field(resolve_field(schema, segments).expect("checked field").path.into_boxed_slice())
        }
        Kind::Call(name, args) => {
            let (i, _) = schema.function(name).expect("checked function");
            Ir::Call(i, args.iter().map(|a| lower(schema, a, selections)).collect())
        }
        Kind::Presence { negated, operand } => Ir::Presence(*negated, Box::new(lower(schema, operand, selections))),
        Kind::Prefix(_, x) => {
            let xi = lower(schema, x, selections);
            match selections.next().expect("checked operator") {
                Selected::Custom(c) => Ir::Custom(c, vec![xi]),
                Selected::Builtin(_) => Ir::Not(Box::new(xi)),
            }
        }
        Kind::Chain { operands, right: false, .. } => {
            let first = lower(schema, &operands[0], selections);
            let mut rest = Vec::with_capacity(operands.len() - 1);
            for o in &operands[1..] {
                let oi = lower(schema, o, selections);
                rest.push((step(selections.next().expect("checked operator")), oi));
            }
            Ir::LeftChain(Box::new(first), rest)
        }
        Kind::Chain { operands, right: true, .. } => {
            let irs: Vec<Ir> = operands.iter().map(|o| lower(schema, o, selections)).collect();
            let mut steps: Vec<Step> =
                (1..operands.len()).map(|_| step(selections.next().expect("checked operator"))).collect();
            steps.reverse();
            Ir::RightChain(irs, steps)
        }
        Kind::Infix(_, l, r) => {
            let (li, ri) = (lower(schema, l, selections), lower(schema, r, selections));
            match selections.next().expect("checked operator") {
                Selected::Custom(c) => Ir::Custom(c, vec![li, ri]),
                Selected::Builtin(op) => match op {
                    Op::And => Ir::LeftChain(Box::new(li), vec![(Step::And, ri)]),
                    Op::Or => Ir::LeftChain(Box::new(li), vec![(Step::Or, ri)]),
                    Op::In | Op::NotIn => {
                        let Ir::Const(Value::List(items)) = &ri else { unreachable!("checked list literal") };
                        let items = items.iter().flatten().cloned().collect();
                        Ir::In(op == Op::NotIn, Box::new(li), items)
                    }
                    Op::Contains => Ir::Contains(Box::new(li), Box::new(ri)),
                    _ => Ir::Cmp(op, Box::new(li), Box::new(ri)),
                },
            }
        }
    }
}

/// The outcome of a subexpression while evaluating.
enum O<'a> {
    V(Cow<'a, Value>),
    Unknown,
    Error,
}

fn boolean<'a>(b: bool) -> O<'a> {
    O::V(Cow::Owned(Value::Bool(b)))
}

/// A truth value: `Some(b)` for a value, `None` for unknown, and `Err` for error.
fn truth(o: &O<'_>) -> Result<Option<bool>, ()> {
    match o {
        O::V(v) => match v.as_ref() {
            Value::Bool(b) => Ok(Some(*b)),
            _ => Ok(None),
        },
        O::Unknown => Ok(None),
        O::Error => Err(()),
    }
}

/// `a and b` and `a or b` under SPEC.md §9.3, given `a`, with `b` evaluated only when `a` does not decide.
fn logic<'a>(and: bool, a: O<'a>, b: impl FnOnce() -> O<'a>) -> O<'a> {
    let a = truth(&a);
    let decided = Ok(Some(!and));
    if a == decided {
        return boolean(!and);
    }
    match (a, truth(&b())) {
        (_, b) if b == decided => boolean(!and),
        (Err(()), _) | (_, Err(())) => O::Error,
        (Ok(Some(_)), Ok(Some(_))) => boolean(and),
        _ => O::Unknown,
    }
}

pub(crate) struct Ctx<'e> {
    pub schema: &'e Schema,
    pub functions: &'e [Option<FunctionImpl>],
    pub operators: &'e [(CustomSignature, Option<OperatorImpl>)],
    pub error: RefCell<Option<String>>,
}

impl Ctx<'_> {
    fn fail<'a>(&self, msg: String) -> O<'a> {
        self.error.borrow_mut().get_or_insert(msg);
        O::Error
    }

    /// Applies one step of a chain to its operands' outcomes.
    fn apply<'a>(&self, s: Step, a: O<'a>, b: impl FnOnce() -> O<'a>) -> O<'a> {
        match s {
            Step::And => logic(true, a, b),
            Step::Or => logic(false, a, b),
            Step::Custom(c) => self.custom(c, vec![a, b()]),
        }
    }

    /// A custom operator application (SPEC.md §9.6).
    fn custom<'a>(&self, c: usize, outcomes: Vec<O<'_>>) -> O<'a> {
        if outcomes.iter().any(|o| matches!(o, O::Error)) {
            return O::Error;
        }
        if outcomes.iter().any(|o| matches!(o, O::Unknown)) {
            return O::Unknown;
        }
        let (sig, imp) = &self.operators[c];
        let mut converted = Vec::with_capacity(outcomes.len());
        for (o, ty) in outcomes.iter().zip(&sig.inputs) {
            let O::V(v) = o else { unreachable!("errors and unknowns were handled") };
            match self.schema.convert(v, ty) {
                Some(cv) => converted.push(cv),
                None => return self.fail("an operand does not conform to the operator's input type".into()),
            }
        }
        let Some(imp) = imp else { return self.fail("the custom operator has no implementation".into()) };
        match imp(&converted) {
            Ok(v) => match self.schema.convert(&v, &sig.result) {
                Some(v) => O::V(Cow::Owned(v)),
                None => self.fail("the custom operator returned a value of the wrong type".into()),
            },
            Err(e) => self.fail(e),
        }
    }
}

impl Ir {
    /// The outcome of the expression for a validated record.
    pub(crate) fn outcome(&self, rec: &Record, ctx: &Ctx<'_>) -> Outcome {
        match self.eval(rec, ctx) {
            O::V(v) => Outcome::Value(v.into_owned()),
            O::Unknown => Outcome::Unknown,
            O::Error => Outcome::Error(ctx.error.borrow_mut().take().unwrap_or_else(|| "evaluation error".to_owned())),
        }
    }

    fn eval<'a>(&'a self, rec: &'a Record, ctx: &Ctx<'_>) -> O<'a> {
        crate::stack::guard(|| self.eval_inner(rec, ctx))
    }

    fn eval_inner<'a>(&'a self, rec: &'a Record, ctx: &Ctx<'_>) -> O<'a> {
        match self {
            Ir::Const(v) => O::V(Cow::Borrowed(v)),
            Ir::Field(path) => {
                let Some(Some(mut cur)) = rec.fields.get(path[0]).map(Option::as_ref) else { return O::Unknown };
                for &i in &path[1..] {
                    match cur {
                        Value::Struct(_, fields) | Value::Incomplete(_, fields) => {
                            match fields.get(i).and_then(Option::as_ref) {
                                Some(v) => cur = v,
                                None => return O::Unknown,
                            }
                        }
                        _ => return O::Unknown,
                    }
                }
                match cur {
                    Value::Incomplete(..) => O::Unknown,
                    v => O::V(Cow::Borrowed(v)),
                }
            }
            Ir::Not(x) => match truth(&x.eval(rec, ctx)) {
                Ok(Some(b)) => boolean(!b),
                Ok(None) => O::Unknown,
                Err(()) => O::Error,
            },
            Ir::LeftChain(first, rest) => {
                let mut acc = first.eval(rec, ctx);
                for (s, operand) in rest {
                    acc = ctx.apply(*s, acc, || operand.eval(rec, ctx));
                }
                acc
            }
            Ir::RightChain(operands, steps) => {
                let (last, init) = operands.split_last().expect("a chain has operands");
                let mut acc = last.eval(rec, ctx);
                for (operand, s) in init.iter().zip(steps).rev() {
                    let a = operand.eval(rec, ctx);
                    acc = ctx.apply(*s, a, || acc);
                }
                acc
            }
            Ir::Cmp(op, l, r) => {
                let (a, b) = match both(l.eval(rec, ctx), r.eval(rec, ctx)) {
                    Ok(pair) => pair,
                    Err(o) => return o,
                };
                let result = match op {
                    Op::Eq => equal(&a, &b),
                    Op::Ne => !equal(&a, &b),
                    _ => match compare(&a, &b) {
                        Some(o) => match op {
                            Op::Lt => o == Ordering::Less,
                            Op::Gt => o == Ordering::Greater,
                            Op::Le => o != Ordering::Greater,
                            Op::Ge => o != Ordering::Less,
                            _ => unreachable!("comparison operator"),
                        },
                        None => return O::Unknown,
                    },
                };
                boolean(result)
            }
            Ir::In(negated, x, items) => match x.eval(rec, ctx) {
                O::Error => O::Error,
                _ if items.is_empty() => boolean(*negated),
                O::Unknown => O::Unknown,
                O::V(v) => boolean(items.iter().any(|it| equal(&v, it)) != *negated),
            },
            Ir::Contains(l, r) => match both(l.eval(rec, ctx), r.eval(rec, ctx)) {
                Ok((a, b)) => match (a.as_ref(), b.as_ref()) {
                    (Value::Str(a), Value::Str(b)) => boolean(contains(a, b)),
                    _ => O::Unknown,
                },
                Err(o) => o,
            },
            Ir::Presence(negated, x) => match x.eval(rec, ctx) {
                O::Error => O::Error,
                O::Unknown => boolean(!*negated),
                O::V(_) => boolean(*negated),
            },
            Ir::Call(i, args) => self.call(*i, args, rec, ctx),
            Ir::Custom(c, operands) => ctx.custom(*c, operands.iter().map(|o| o.eval(rec, ctx)).collect()),
        }
    }

    /// A function call (SPEC.md §9.5): errors first, then missing required arguments, then conversion.
    fn call<'a>(&'a self, i: usize, args: &'a [Ir], rec: &'a Record, ctx: &Ctx<'_>) -> O<'a> {
        let f = &ctx.schema.functions[i];
        let outcomes: Vec<O<'_>> = args.iter().map(|a| a.eval(rec, ctx)).collect();
        if outcomes.iter().any(|o| matches!(o, O::Error)) {
            return O::Error;
        }
        let missing_required =
            f.params.iter().enumerate().any(|(k, p)| !p.ty.optional && !matches!(outcomes.get(k), Some(O::V(_))));
        if missing_required {
            return O::Unknown;
        }
        let mut values: Vec<Option<Value>> = Vec::with_capacity(f.params.len());
        for (k, p) in f.params.iter().enumerate() {
            match outcomes.get(k) {
                Some(O::V(v)) => match ctx.schema.convert(v, &p.ty.ty) {
                    Some(cv) => values.push(Some(cv)),
                    None => {
                        return ctx.fail(format!("argument {} of {} does not conform to its type", p.name, f.name));
                    }
                },
                _ => values.push(None),
            }
        }
        let Some(Some(imp)) = ctx.functions.get(i) else {
            return ctx.fail(format!("the engine has no implementation for {}", f.name));
        };
        match imp(&values) {
            Ok(None) if f.result.optional => O::Unknown,
            Ok(None) => ctx.fail(format!("{} returned null for a required result", f.name)),
            Ok(Some(v)) => match ctx.schema.convert(&v, &f.result.ty) {
                Some(v) => O::V(Cow::Owned(v)),
                None => ctx.fail(format!("{} returned a value of the wrong type", f.name)),
            },
            Err(e) => ctx.fail(format!("{} failed: {e}", f.name)),
        }
    }
}

/// Both operands' values, or the outcome when either is error (first) or unknown.
fn both<'a>(a: O<'a>, b: O<'a>) -> Result<(Cow<'a, Value>, Cow<'a, Value>), O<'a>> {
    match (a, b) {
        (O::Error, _) | (_, O::Error) => Err(O::Error),
        (O::V(a), O::V(b)) => Ok((a, b)),
        _ => Err(O::Unknown),
    }
}

/// Whether an expression of this result type can match: its result type is `Bool` itself, not a custom type based
/// on `Bool` (SPEC.md §7.6, §9.8).
pub(crate) fn is_bool(ty: &Ty) -> bool {
    *ty == Ty::Prim(Prim::Bool)
}
/// Whether `needle` occurs in `haystack`. A short haystack is searched directly, which saves building the searcher
/// `str::contains` builds. Both are UTF-8, so a match of the bytes starts and ends on character boundaries.
fn contains(haystack: &str, needle: &str) -> bool {
    let (h, n) = (haystack.as_bytes(), needle.as_bytes());
    if n.is_empty() {
        return true;
    }
    if h.len() <= 64 { h.windows(n.len()).any(|w| w == n) } else { haystack.contains(needle) }
}

#[cfg(test)]
mod tests {
    #[test]
    fn contains_matches_str_contains() {
        let long = "x".repeat(70) + "needle";
        for (h, n) in [
            ("bob", "ob"),
            ("bob", ""),
            ("", ""),
            ("", "a"),
            ("ab", "abc"),
            ("héllo", "él"),
            ("héllo", "l"),
            ("aaa", "aa"),
            ("abc", "c"),
            ("abc", "d"),
            (long.as_str(), "needle"),
            (long.as_str(), "needles"),
        ] {
            assert_eq!(super::contains(h, n), h.contains(n), "{h:?} {n:?}");
        }
    }
}
