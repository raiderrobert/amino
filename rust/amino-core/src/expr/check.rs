//! Static typing of expressions (SPEC.md §7), visiting the parse tree in post-order as §7.7 step 3 requires.

use crate::error::{Code, Error, Result};
use crate::expr::ops::{Op, Preset};
use crate::expr::parse::{Kind, Node};
use crate::literal::Lit;
use crate::schema::Schema;
use crate::types::{Elem, Prim, Ty};

/// What a field reference resolves to: its index path through the record and its declared type.
#[derive(Clone, Debug)]
pub struct FieldRef<'s> {
    pub path: Vec<usize>,
    pub ty: &'s Elem,
}

/// Resolves a field path against the schema (SPEC.md §5.9).
pub fn resolve_field<'s>(schema: &'s Schema, segments: &[String]) -> Option<FieldRef<'s>> {
    let (first, rest) = segments.split_first()?;
    let (i, f) = schema.field(first)?;
    let mut path = vec![i];
    let mut ty = &f.ty;
    for seg in rest {
        let Ty::Struct(s) = ty.ty else { return None };
        let (j, sf) = schema.structs[s].field(seg)?;
        path.push(j);
        ty = &sf.ty;
    }
    Some(FieldRef { path, ty })
}

/// The static type of a literal (SPEC.md §7.1).
pub fn lit_type(l: &Lit) -> Ty {
    match l {
        Lit::Int(_) => Ty::Prim(Prim::Int),
        Lit::Float(_) => Ty::Prim(Prim::Float),
        Lit::Str(_) => Ty::Prim(Prim::Str),
        Lit::Bool(_) => Ty::Prim(Prim::Bool),
        Lit::List(items) => Ty::List(items.iter().map(|i| Elem::required(lit_type(i))).collect()),
    }
}

pub struct Checker<'s> {
    pub schema: &'s Schema,
    pub preset: Preset,
}

fn mismatch(n: &Node, msg: impl Into<String>) -> Error {
    Error::at(Code::TypeMismatch, n.start, msg)
}

impl<'s> Checker<'s> {
    /// SPEC.md §7.2: both have a primitive base type, and the bases are equal or both numeric.
    pub fn comparable(&self, a: &Ty, b: &Ty) -> bool {
        match (self.schema.prim(a), self.schema.prim(b)) {
            (Some(x), Some(y)) => x == y || (x.is_numeric() && y.is_numeric()),
            _ => false,
        }
    }

    /// SPEC.md §7.2: whether a static type is assignable to a declared type.
    pub fn assignable(&self, a: &Ty, t: &Ty) -> bool {
        if let (Some(pa), Some(pt)) = (self.schema.prim(a), self.schema.prim(t)) {
            return pa == pt || (pa == Prim::Int && pt == Prim::Float);
        }
        match (a, t) {
            (Ty::Struct(x), Ty::Struct(y)) => x == y,
            (Ty::List(xs), Ty::List(us)) => xs.iter().all(|x| us.iter().any(|u| self.assignable(&x.ty, &u.ty))),
            _ => false,
        }
    }

    fn base_is(&self, t: &Ty, p: Prim) -> bool {
        self.schema.prim(t) == Some(p)
    }

    /// Checks a whole expression and returns its result type (SPEC.md §7.6, §7.7 steps 3 and 4).
    pub fn check(&self, root: &Node) -> Result<Ty> {
        let ty = self.type_of(root)?;
        if matches!(ty, Ty::List(_) | Ty::Struct(_)) {
            return Err(mismatch(
                root,
                format!("the expression's type is {}, not a primitive or custom type", self.schema.type_name(&ty)),
            ));
        }
        Ok(ty)
    }

    /// The static type of a subexpression, or the first error in post-order.
    pub fn type_of(&self, n: &Node) -> Result<Ty> {
        match &n.kind {
            Kind::Lit(l) => Ok(lit_type(l)),
            Kind::Field(segments) => match resolve_field(self.schema, segments) {
                Some(f) => Ok(f.ty.ty.clone()),
                None => Err(Error::at(Code::UnknownField, n.start, format!("unknown field {}", segments.join(".")))),
            },
            Kind::Call(name, args) => {
                let mut arg_types = Vec::with_capacity(args.len());
                for a in args {
                    arg_types.push(self.type_of(a)?);
                }
                let Some((_, f)) = self.schema.function(name) else {
                    return Err(Error::at(Code::UnknownFunction, n.start, format!("unknown function {name}")));
                };
                let (required, total) = (f.required(), f.params.len());
                if arg_types.len() < required || arg_types.len() > total {
                    let want = if required == total { format!("{total}") } else { format!("{required} to {total}") };
                    return Err(mismatch(n, format!("{name} takes {want} arguments, got {}", arg_types.len())));
                }
                for ((a, t), p) in args.iter().zip(&arg_types).zip(&f.params) {
                    if !self.assignable(t, &p.ty.ty) {
                        return Err(mismatch(
                            a,
                            format!(
                                "argument {} of {name} is {}, not {}",
                                p.name,
                                self.schema.type_name(t),
                                self.schema.type_name(&p.ty.ty)
                            ),
                        ));
                    }
                }
                Ok(f.result.ty.clone())
            }
            Kind::Prefix(op, operand) => {
                let t = self.type_of(operand)?;
                self.enabled(*op, n)?;
                if !self.base_is(&t, Prim::Bool) {
                    return Err(mismatch(
                        n,
                        format!("{} needs a Bool operand, got {}", op.token(), self.schema.type_name(&t)),
                    ));
                }
                Ok(Ty::Prim(Prim::Bool))
            }
            Kind::Infix(op, l, r) => {
                let lt = self.type_of(l)?;
                let rt = self.type_of(r)?;
                self.enabled(*op, n)?;
                let ok = match op {
                    Op::And | Op::Or => self.base_is(&lt, Prim::Bool) && self.base_is(&rt, Prim::Bool),
                    Op::Eq | Op::Ne => self.comparable(&lt, &rt),
                    Op::Lt | Op::Gt | Op::Le | Op::Ge => {
                        self.comparable(&lt, &rt) && !self.base_is(&lt, Prim::Bool) && !self.base_is(&rt, Prim::Bool)
                    }
                    Op::In | Op::NotIn => match (&r.kind, &rt) {
                        (Kind::Lit(Lit::List(_)), Ty::List(elems)) => {
                            self.schema.prim(&lt).is_some() && elems.iter().all(|e| self.comparable(&lt, &e.ty))
                        }
                        _ => false,
                    },
                    Op::Contains => self.base_is(&lt, Prim::Str) && self.base_is(&rt, Prim::Str),
                    Op::Not => unreachable!("not is prefix"),
                };
                if !ok {
                    return Err(mismatch(
                        n,
                        format!(
                            "{} cannot apply to {} and {}",
                            op.token(),
                            self.schema.type_name(&lt),
                            self.schema.type_name(&rt)
                        ),
                    ));
                }
                Ok(Ty::Prim(Prim::Bool))
            }
        }
    }

    fn enabled(&self, op: Op, n: &Node) -> Result<()> {
        if self.preset.enables(op) {
            Ok(())
        } else {
            Err(Error::at(Code::UnknownOperator, n.start, format!("operator {} is not enabled", op.token())))
        }
    }
}
