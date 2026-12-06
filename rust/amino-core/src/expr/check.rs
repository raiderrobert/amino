//! Static typing of expressions (SPEC.md §7), visiting the parse tree in post-order as §7.7 step 5 requires.

use crate::error::{Code, Error, Result};
use crate::expr::ops::{Op, OperatorSet, Preset};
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

/// A custom operator definition with its types resolved against the schema.
#[derive(Clone, Debug)]
pub struct CustomSignature {
    pub inputs: Vec<Ty>,
    pub result: Ty,
}

/// Which definition an operator application selected (SPEC.md §7.5).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Selected {
    Builtin(Op),
    Custom(usize),
}

pub struct Checker<'s> {
    pub schema: &'s Schema,
    pub preset: Preset,
    pub ops: &'s OperatorSet,
    pub customs: &'s [CustomSignature],
    /// The definition each operator application selected, in the post-order the check visits them.
    pub selections: std::cell::RefCell<Vec<Selected>>,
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
            (Ty::List(xs), Ty::List(us)) => {
                xs.iter().all(|x| us.iter().any(|u| (u.optional || !x.optional) && self.assignable(&x.ty, &u.ty)))
            }
            _ => false,
        }
    }

    fn base_is(&self, t: &Ty, p: Prim) -> bool {
        self.schema.prim(t) == Some(p)
    }

    /// Checks a whole expression and returns its result type (SPEC.md §7.6, §7.7 steps 5 and 6).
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
        crate::stack::guard(|| self.type_of_inner(n))
    }

    fn type_of_inner(&self, n: &Node) -> Result<Ty> {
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
            Kind::Presence { operand, .. } => {
                self.type_of(operand)?;
                if !matches!(operand.kind, Kind::Field(_) | Kind::Call(..)) {
                    return Err(mismatch(n, "a presence test needs a field reference or a function call"));
                }
                Ok(Ty::Prim(Prim::Bool))
            }
            Kind::Prefix(tok, operand) => {
                let t = self.type_of(operand)?;
                let (selected, ty) = self.select(*tok, &[t], None, n.start)?;
                self.selections.borrow_mut().push(selected);
                Ok(ty)
            }
            Kind::Infix(tok, l, r) => {
                let lt = self.type_of(l)?;
                let rt = self.type_of(r)?;
                let (selected, ty) = self.select(*tok, &[lt, rt], Some(r), n.start)?;
                self.selections.borrow_mut().push(selected);
                Ok(ty)
            }
            Kind::Chain { tokens, operands, right: false } => {
                let mut ty = self.type_of(&operands[0])?;
                for (tok, operand) in tokens.iter().zip(&operands[1..]) {
                    let rt = self.type_of(operand)?;
                    let (selected, result) = self.select(*tok, &[ty, rt], Some(operand), n.start)?;
                    self.selections.borrow_mut().push(selected);
                    ty = result;
                }
                Ok(ty)
            }
            Kind::Chain { tokens, operands, right: true } => {
                let types = operands.iter().map(|o| self.type_of(o)).collect::<Result<Vec<Ty>>>()?;
                let mut types = types.into_iter();
                let mut ty = types.next_back().expect("a chain has operands");
                for (i, tok) in tokens.iter().enumerate().rev() {
                    let lt = types.next_back().expect("one operand per token");
                    let (selected, result) = self.select(*tok, &[lt, ty], None, operands[i].start)?;
                    self.selections.borrow_mut().push(selected);
                    ty = result;
                }
                Ok(ty)
            }
        }
    }

    /// Selects the definition for an operator application (SPEC.md §7.5) and returns it with its result type.
    /// `right_operand` is the right operand's node when it is written in the application, for the list-literal
    /// rule of `in`; `at` is the application's position, for errors.
    pub fn select(&self, tok: usize, types: &[Ty], right_operand: Option<&Node>, at: usize) -> Result<(Selected, Ty)> {
        let entry = &self.ops.entries[tok];
        let builtin = entry.builtin.filter(|op| self.preset.enables(*op));
        if builtin.is_none() && entry.customs.is_empty() {
            return Err(Error::at(Code::UnknownOperator, at, format!("operator {} is not enabled", entry.text)));
        }
        let names: Vec<String> = types.iter().map(|t| self.schema.type_name(t)).collect();
        for &c in &entry.customs {
            let sig = &self.customs[c];
            if sig.inputs.iter().map(|t| self.schema.type_name(t)).eq(names.iter().cloned()) {
                return Ok((Selected::Custom(c), sig.result.clone()));
            }
        }
        if let Some(op) = builtin
            && self.builtin_rule(op, right_operand, types)
        {
            return Ok((Selected::Builtin(op), Ty::Prim(Prim::Bool)));
        }
        for &c in &entry.customs {
            let sig = &self.customs[c];
            if sig.inputs.iter().zip(types).all(|(input, t)| self.assignable(t, input)) {
                return Ok((Selected::Custom(c), sig.result.clone()));
            }
        }
        Err(Error::at(Code::TypeMismatch, at, format!("{} cannot apply to {}", entry.text, names.join(" and "))))
    }

    /// The operand rules of SPEC.md §7.3.
    fn builtin_rule(&self, op: Op, right_operand: Option<&Node>, types: &[Ty]) -> bool {
        match op {
            Op::Not => self.base_is(&types[0], Prim::Bool),
            Op::And | Op::Or => self.base_is(&types[0], Prim::Bool) && self.base_is(&types[1], Prim::Bool),
            Op::Eq | Op::Ne => self.comparable(&types[0], &types[1]),
            Op::Lt | Op::Gt | Op::Le | Op::Ge => {
                self.comparable(&types[0], &types[1])
                    && !self.base_is(&types[0], Prim::Bool)
                    && !self.base_is(&types[1], Prim::Bool)
            }
            Op::In | Op::NotIn => match (right_operand.map(|n| &n.kind), &types[1]) {
                (Some(Kind::Lit(Lit::List(_))), Ty::List(elems)) => {
                    self.schema.prim(&types[0]).is_some() && elems.iter().all(|e| self.comparable(&types[0], &e.ty))
                }
                _ => false,
            },
            Op::Contains => self.base_is(&types[0], Prim::Str) && self.base_is(&types[1], Prim::Str),
        }
    }
}
