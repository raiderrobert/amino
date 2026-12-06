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
use crate::types::Ty;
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

/// A checked expression lowered for evaluation.
#[derive(Clone, Debug)]
pub(crate) enum Ir {
    Const(Value),
    Field(Box<[usize]>),
    Call(usize, Vec<Ir>),
    Not(Box<Ir>),
    And(Box<Ir>, Box<Ir>),
    Or(Box<Ir>, Box<Ir>),
    Cmp(Op, Box<Ir>, Box<Ir>),
    In(bool, Box<Ir>, Vec<Value>),
    Contains(Box<Ir>, Box<Ir>),
    Presence(bool, Box<Ir>),
    Custom(usize, Vec<Ir>),
}

/// Lowers a parse tree that has passed type checking, with the definitions the check selected, in post-order.
pub(crate) fn lower(schema: &Schema, n: &Node, selections: &mut impl Iterator<Item = Selected>) -> Ir {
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
        Kind::Infix(_, l, r) => {
            let (li, ri) = (lower(schema, l, selections), lower(schema, r, selections));
            match selections.next().expect("checked operator") {
                Selected::Custom(c) => Ir::Custom(c, vec![li, ri]),
                Selected::Builtin(op) => {
                    let (l, r) = (Box::new(li), Box::new(ri));
                    match op {
                        Op::And => Ir::And(l, r),
                        Op::Or => Ir::Or(l, r),
                        Op::In | Op::NotIn => {
                            let Ir::Const(Value::List(items)) = *r else { unreachable!("checked list literal") };
                            Ir::In(op == Op::NotIn, l, items.into_iter().flatten().collect())
                        }
                        Op::Contains => Ir::Contains(l, r),
                        _ => Ir::Cmp(op, l, r),
                    }
                }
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
        match self {
            Ir::Const(v) => O::V(Cow::Borrowed(v)),
            Ir::Field(path) => {
                let Some(Some(mut cur)) = rec.fields.get(path[0]).map(Option::as_ref) else { return O::Unknown };
                for &i in &path[1..] {
                    match cur {
                        Value::Struct(fields) | Value::Incomplete(fields) => {
                            match fields.get(i).and_then(Option::as_ref) {
                                Some(v) => cur = v,
                                None => return O::Unknown,
                            }
                        }
                        _ => return O::Unknown,
                    }
                }
                match cur {
                    Value::Incomplete(_) => O::Unknown,
                    v => O::V(Cow::Borrowed(v)),
                }
            }
            Ir::Not(x) => match truth(&x.eval(rec, ctx)) {
                Ok(Some(b)) => boolean(!b),
                Ok(None) => O::Unknown,
                Err(()) => O::Error,
            },
            Ir::And(l, r) => {
                let a = truth(&l.eval(rec, ctx));
                if a == Ok(Some(false)) {
                    return boolean(false);
                }
                let b = truth(&r.eval(rec, ctx));
                match (a, b) {
                    (_, Ok(Some(false))) => boolean(false),
                    (Err(()), _) | (_, Err(())) => O::Error,
                    (Ok(Some(true)), Ok(Some(true))) => boolean(true),
                    _ => O::Unknown,
                }
            }
            Ir::Or(l, r) => {
                let a = truth(&l.eval(rec, ctx));
                if a == Ok(Some(true)) {
                    return boolean(true);
                }
                let b = truth(&r.eval(rec, ctx));
                match (a, b) {
                    (_, Ok(Some(true))) => boolean(true),
                    (Err(()), _) | (_, Err(())) => O::Error,
                    (Ok(Some(false)), Ok(Some(false))) => boolean(false),
                    _ => O::Unknown,
                }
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
                    (Value::Str(a), Value::Str(b)) => boolean(a.contains(b.as_str())),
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
            Ir::Custom(c, operands) => {
                let mut values = Vec::with_capacity(operands.len());
                let mut unknown = false;
                for o in operands {
                    match o.eval(rec, ctx) {
                        O::Error => return O::Error,
                        O::Unknown => unknown = true,
                        O::V(v) => values.push(v.into_owned()),
                    }
                }
                if unknown {
                    return O::Unknown;
                }
                let (sig, imp) = &ctx.operators[*c];
                let mut converted = Vec::with_capacity(values.len());
                for (v, ty) in values.iter().zip(&sig.inputs) {
                    match ctx.schema.convert(v, ty) {
                        Some(cv) => converted.push(cv),
                        None => return ctx.fail("an operand does not conform to the operator's input type".into()),
                    }
                }
                let Some(imp) = imp else { return ctx.fail("the custom operator has no implementation".into()) };
                match imp(&converted) {
                    Ok(v) => match ctx.schema.convert(&v, &sig.result) {
                        Some(v) => O::V(Cow::Owned(v)),
                        None => ctx.fail("the custom operator returned a value of the wrong type".into()),
                    },
                    Err(e) => ctx.fail(e),
                }
            }
        }
    }

    /// A function call (SPEC.md §9.5).
    fn call<'a>(&'a self, i: usize, args: &'a [Ir], rec: &'a Record, ctx: &Ctx<'_>) -> O<'a> {
        let f = &ctx.schema.functions[i];
        let outcomes: Vec<O<'_>> = args.iter().map(|a| a.eval(rec, ctx)).collect();
        if outcomes.iter().any(|o| matches!(o, O::Error)) {
            return O::Error;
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
                Some(O::Unknown) | None if p.ty.optional => values.push(None),
                Some(O::Unknown) | None => return O::Unknown,
                Some(O::Error) => unreachable!("errors were handled"),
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

/// Whether a resolved type is `Bool`-based, for the matching rule of SPEC.md §9.8.
pub(crate) fn is_bool(schema: &Schema, ty: &Ty) -> bool {
    schema.prim(ty) == Some(crate::types::Prim::Bool)
}
