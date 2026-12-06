//! Evaluation (SPEC.md §9): three-valued logic over values and unknown.

use std::borrow::Cow;
use std::cmp::Ordering;
use std::sync::Arc;

use crate::expr::check::resolve_field;
use crate::expr::ops::Op;
use crate::expr::parse::{Kind, Node};
use crate::record::{Record, lit_value};
use crate::schema::Schema;
use crate::value::{Value, compare, equal};

/// A function implementation: receives one argument per parameter (`None` for unknown or omitted optional
/// arguments) and returns a value, `None` for null, or an error message.
pub type FunctionImpl = Arc<dyn Fn(&[Option<Value>]) -> Result<Option<Value>, String> + Send + Sync>;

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
}

/// Lowers a parse tree that has passed type checking.
pub(crate) fn lower(schema: &Schema, n: &Node) -> Ir {
    match &n.kind {
        Kind::Lit(l) => Ir::Const(lit_value(l)),
        Kind::Field(segments) => {
            Ir::Field(resolve_field(schema, segments).expect("checked field").path.into_boxed_slice())
        }
        Kind::Call(name, args) => {
            let (i, _) = schema.function(name).expect("checked function");
            Ir::Call(i, args.iter().map(|a| lower(schema, a)).collect())
        }
        Kind::Prefix(_, x) => Ir::Not(Box::new(lower(schema, x))),
        Kind::Infix(op, l, r) => {
            let (l, r) = (Box::new(lower(schema, l)), Box::new(lower(schema, r)));
            match op {
                Op::And => Ir::And(l, r),
                Op::Or => Ir::Or(l, r),
                Op::In | Op::NotIn => {
                    let Ir::Const(Value::List(items)) = *r else { unreachable!("checked list literal") };
                    Ir::In(*op == Op::NotIn, l, items.into_iter().flatten().collect())
                }
                Op::Contains => Ir::Contains(l, r),
                _ => Ir::Cmp(*op, l, r),
            }
        }
    }
}

type V<'a> = Option<Cow<'a, Value>>;

fn boolean<'a>(b: bool) -> V<'a> {
    Some(Cow::Owned(Value::Bool(b)))
}

fn truth(v: &V<'_>) -> Option<bool> {
    match v.as_deref() {
        Some(Value::Bool(b)) => Some(*b),
        _ => None,
    }
}

pub(crate) struct Ctx<'e> {
    pub schema: &'e Schema,
    pub functions: &'e [Option<FunctionImpl>],
    pub errors: std::cell::Cell<usize>,
}

impl Ir {
    /// The value of the expression for a record, or `None` for unknown.
    pub(crate) fn eval<'a>(&'a self, rec: &'a Record, ctx: &Ctx<'_>) -> V<'a> {
        match self {
            Ir::Const(v) => Some(Cow::Borrowed(v)),
            Ir::Field(path) => {
                let mut cur = rec.fields.get(path[0])?.as_ref()?;
                for &i in &path[1..] {
                    match cur {
                        Value::Struct(fields) => cur = fields.get(i)?.as_ref()?,
                        _ => return None,
                    }
                }
                Some(Cow::Borrowed(cur))
            }
            Ir::Not(x) => truth(&x.eval(rec, ctx)).map(|b| Cow::Owned(Value::Bool(!b))),
            Ir::And(l, r) => {
                let a = truth(&l.eval(rec, ctx));
                if a == Some(false) {
                    return boolean(false);
                }
                match (a, truth(&r.eval(rec, ctx))) {
                    (_, Some(false)) => boolean(false),
                    (Some(true), Some(true)) => boolean(true),
                    _ => None,
                }
            }
            Ir::Or(l, r) => {
                let a = truth(&l.eval(rec, ctx));
                if a == Some(true) {
                    return boolean(true);
                }
                match (a, truth(&r.eval(rec, ctx))) {
                    (_, Some(true)) => boolean(true),
                    (Some(false), Some(false)) => boolean(false),
                    _ => None,
                }
            }
            Ir::Cmp(op, l, r) => {
                let a = l.eval(rec, ctx)?;
                let b = r.eval(rec, ctx)?;
                let result = match op {
                    Op::Eq => equal(&a, &b),
                    Op::Ne => !equal(&a, &b),
                    _ => {
                        let o = compare(&a, &b)?;
                        match op {
                            Op::Lt => o == Ordering::Less,
                            Op::Gt => o == Ordering::Greater,
                            Op::Le => o != Ordering::Greater,
                            Op::Ge => o != Ordering::Less,
                            _ => unreachable!("comparison operator"),
                        }
                    }
                };
                boolean(result)
            }
            Ir::In(negated, x, items) => {
                if items.is_empty() {
                    return boolean(*negated);
                }
                let v = x.eval(rec, ctx)?;
                let found = items.iter().any(|it| equal(&v, it));
                boolean(found != *negated)
            }
            Ir::Contains(l, r) => match (l.eval(rec, ctx)?.as_ref(), r.eval(rec, ctx)?.as_ref()) {
                (Value::Str(a), Value::Str(b)) => boolean(a.contains(b.as_str())),
                _ => None,
            },
            Ir::Call(i, args) => {
                let f = &ctx.schema.functions[*i];
                let mut values = Vec::with_capacity(f.params.len());
                for (k, p) in f.params.iter().enumerate() {
                    let v = args.get(k).and_then(|a| a.eval(rec, ctx)).map(Cow::into_owned);
                    if v.is_none() && !p.ty.optional {
                        return None;
                    }
                    values.push(v);
                }
                let Some(Some(imp)) = ctx.functions.get(*i) else {
                    ctx.errors.set(ctx.errors.get() + 1);
                    return None;
                };
                match imp(&values) {
                    Ok(None) if f.result.optional => None,
                    Ok(Some(v)) if ctx.schema.value_conforms(&v, &f.result.ty) => Some(Cow::Owned(v)),
                    _ => {
                        ctx.errors.set(ctx.errors.get() + 1);
                        None
                    }
                }
            }
        }
    }
}
