//! Records (SPEC.md §8): the JSON data model, value conformance, constraint checking, and loose validation.

use std::cmp::Ordering;

use crate::literal::Lit;
use crate::schema::{Constraint, Field, Schema};
use crate::types::{Elem, Prim, Ty};
use crate::value::{Value, compare, equal};

/// A value in the JSON data model (RFC 8259), as a record or part of one. Integers that fit in `i64` are `Int`.
#[derive(Clone, Debug, PartialEq)]
pub enum Json {
    Null,
    Bool(bool),
    Int(i64),
    Float(f64),
    Str(String),
    Array(Vec<Json>),
    Object(Vec<(String, Json)>),
}

impl Json {
    /// The value of `key` in an object; the last one wins when a key repeats.
    pub fn get(&self, key: &str) -> Option<&Json> {
        match self {
            Json::Object(entries) => entries.iter().rev().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }
}

#[cfg(feature = "json")]
impl From<&serde_json::Value> for Json {
    fn from(v: &serde_json::Value) -> Self {
        use serde_json::Value as V;
        match v {
            V::Null => Json::Null,
            V::Bool(b) => Json::Bool(*b),
            V::Number(n) => match n.as_i64() {
                Some(i) => Json::Int(i),
                None => Json::Float(n.as_f64().unwrap_or(f64::NAN)),
            },
            V::String(s) => Json::Str(s.clone()),
            V::Array(items) => Json::Array(items.iter().map(Json::from).collect()),
            V::Object(map) => Json::Object(map.iter().map(|(k, v)| (k.clone(), Json::from(v))).collect()),
        }
    }
}

#[cfg(feature = "json")]
impl Json {
    /// Parses JSON text.
    pub fn parse(text: &str) -> Result<Json, String> {
        serde_json::from_str::<serde_json::Value>(text).map(|v| Json::from(&v)).map_err(|e| e.to_string())
    }
}

/// A record after validation: top-level field values in schema order, `None` where the path is missing.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Record {
    pub fields: Vec<Option<Value>>,
}

/// The value a literal denotes.
pub fn lit_value(l: &Lit) -> Value {
    match l {
        Lit::Int(v) => Value::Int(*v),
        Lit::Float(v) => Value::Float(*v),
        Lit::Str(s) => Value::Str(s.clone()),
        Lit::Bool(b) => Value::Bool(*b),
        Lit::List(items) => Value::List(items.iter().map(|i| Some(lit_value(i))).collect()),
    }
}

const TWO_63: f64 = 9_223_372_036_854_775_808.0;

impl Schema {
    /// Validates a record in loose mode (SPEC.md §8.5): each smallest non-conforming field path becomes missing and is
    /// named in the returned warnings. A record conforms when there are no warnings.
    pub fn validate_record(&self, record: &Json) -> (Record, Vec<String>) {
        let mut warnings = Vec::new();
        let fields = self.object_fields(&self.fields, record, "", &mut warnings);
        (Record { fields }, warnings)
    }

    fn object_fields(
        &self,
        fields: &[Field],
        obj: &Json,
        prefix: &str,
        warnings: &mut Vec<String>,
    ) -> Vec<Option<Value>> {
        fields
            .iter()
            .map(|f| {
                let path = if prefix.is_empty() { f.name.clone() } else { format!("{prefix}.{}", f.name) };
                self.loose_field(f, obj.get(&f.name), path, warnings)
            })
            .collect()
    }

    fn loose_field(&self, f: &Field, v: Option<&Json>, path: String, warnings: &mut Vec<String>) -> Option<Value> {
        let v = match v {
            None | Some(Json::Null) => {
                if !f.ty.optional {
                    warnings.push(path);
                }
                return None;
            }
            Some(v) => v,
        };
        if let Ty::Struct(s) = f.ty.ty {
            return match v {
                Json::Object(_) => Some(Value::Struct(self.object_fields(&self.structs[s].fields, v, &path, warnings))),
                _ => {
                    warnings.push(path);
                    None
                }
            };
        }
        match self.conform(v, &f.ty.ty) {
            Some(val) if self.constraints_hold(&val, &f.constraints) => Some(val),
            _ => {
                warnings.push(path);
                None
            }
        }
    }

    /// The value of `v` as type `ty` when it conforms (SPEC.md §8.2), constraints of nested struct fields included.
    pub fn conform(&self, v: &Json, ty: &Ty) -> Option<Value> {
        match ty {
            Ty::Prim(p) => conform_prim(v, *p),
            Ty::Custom(i) => {
                let ct = &self.custom_types[*i];
                let val = conform_prim(v, ct.base)?;
                (ct.validator)(&val).then_some(val)
            }
            Ty::List(elems) => match v {
                Json::Array(items) => {
                    let mut out = Vec::with_capacity(items.len());
                    for item in items {
                        out.push(self.conform_elem(item, elems)?);
                    }
                    Some(Value::List(out))
                }
                _ => None,
            },
            Ty::Struct(s) => match v {
                Json::Object(_) => {
                    let mut out = Vec::new();
                    for f in &self.structs[*s].fields {
                        match v.get(&f.name) {
                            None | Some(Json::Null) if f.ty.optional => out.push(None),
                            None | Some(Json::Null) => return None,
                            Some(fv) => {
                                let val = self.conform(fv, &f.ty.ty)?;
                                if !self.constraints_hold(&val, &f.constraints) {
                                    return None;
                                }
                                out.push(Some(val));
                            }
                        }
                    }
                    Some(Value::Struct(out))
                }
                _ => None,
            },
        }
    }

    /// One list element: it conforms to some element type, and null conforms only to an optional one.
    fn conform_elem(&self, item: &Json, elems: &[Elem]) -> Option<Option<Value>> {
        if matches!(item, Json::Null) {
            return elems.iter().any(|e| e.optional).then_some(None);
        }
        elems.iter().find_map(|e| self.conform(item, &e.ty)).map(Some)
    }

    /// Whether every constraint holds for a present value (SPEC.md §8.3).
    pub fn constraints_hold(&self, val: &Value, constraints: &[Constraint]) -> bool {
        constraints.iter().all(|c| constraint_holds(val, c))
    }

    /// Whether a value returned by a function conforms to its declared result type, without constraints (SPEC.md §9.5).
    pub fn value_conforms(&self, val: &Value, ty: &Ty) -> bool {
        match (ty, val) {
            (Ty::Prim(Prim::Int), Value::Int(_)) => true,
            (Ty::Prim(Prim::Float), Value::Float(f)) => f.is_finite(),
            (Ty::Prim(Prim::Float), Value::Int(_)) => true,
            (Ty::Prim(Prim::Str), Value::Str(_)) => true,
            (Ty::Prim(Prim::Bool), Value::Bool(_)) => true,
            (Ty::Custom(i), v) => {
                let ct = &self.custom_types[*i];
                self.value_conforms(v, &Ty::Prim(ct.base)) && (ct.validator)(v)
            }
            (Ty::List(elems), Value::List(items)) => items.iter().all(|it| match it {
                None => elems.iter().any(|e| e.optional),
                Some(v) => elems.iter().any(|e| self.value_conforms(v, &e.ty)),
            }),
            (Ty::Struct(s), Value::Struct(fields)) => {
                let st = &self.structs[*s];
                fields.len() == st.fields.len()
                    && st.fields.iter().zip(fields).all(|(f, v)| match v {
                        None => f.ty.optional,
                        Some(v) => self.value_conforms(v, &f.ty.ty),
                    })
            }
            _ => false,
        }
    }
}

fn conform_prim(v: &Json, p: Prim) -> Option<Value> {
    match (p, v) {
        (Prim::Int, Json::Int(i)) => Some(Value::Int(*i)),
        (Prim::Int, Json::Float(f)) if f.fract() == 0.0 && *f >= -TWO_63 && *f < TWO_63 => Some(Value::Int(*f as i64)),
        (Prim::Float, Json::Float(f)) if f.is_finite() => Some(Value::Float(*f)),
        (Prim::Float, Json::Int(i)) => Some(Value::Float(*i as f64)),
        (Prim::Str, Json::Str(s)) => Some(Value::Str(s.clone())),
        (Prim::Bool, Json::Bool(b)) => Some(Value::Bool(*b)),
        _ => None,
    }
}

fn cmp_lit(val: &Value, l: &Lit) -> Option<Ordering> {
    compare(val, &lit_value(l))
}

fn constraint_holds(val: &Value, c: &Constraint) -> bool {
    let len = |v: &Value| match v {
        Value::Str(s) => Some(s.chars().count() as u64),
        _ => None,
    };
    let items = |v: &Value| match v {
        Value::List(xs) => Some(xs.len() as u64),
        _ => None,
    };
    match c {
        Constraint::Min(l) => cmp_lit(val, l).is_some_and(|o| o != Ordering::Less),
        Constraint::Max(l) => cmp_lit(val, l).is_some_and(|o| o != Ordering::Greater),
        Constraint::ExclusiveMin(l) => cmp_lit(val, l) == Some(Ordering::Greater),
        Constraint::ExclusiveMax(l) => cmp_lit(val, l) == Some(Ordering::Less),
        Constraint::MinLength(n) => len(val).is_some_and(|l| l >= *n),
        Constraint::MaxLength(n) => len(val).is_some_and(|l| l <= *n),
        Constraint::ExactLength(n) => len(val) == Some(*n),
        Constraint::Pattern(p) => matches!(val, Value::Str(s) if p.regex.is_match(s)),
        Constraint::OneOf(options) => options.iter().any(|o| equal(val, &lit_value(o))),
        Constraint::Const(l) => equal(val, &lit_value(l)),
        Constraint::MinItems(n) => items(val).is_some_and(|l| l >= *n),
        Constraint::MaxItems(n) => items(val).is_some_and(|l| l <= *n),
        Constraint::Unique(false) => true,
        Constraint::Unique(true) => match val {
            Value::List(xs) => {
                let present: Vec<&Value> = xs.iter().flatten().collect();
                present.iter().enumerate().all(|(i, a)| present[i + 1..].iter().all(|b| !equal(a, b)))
            }
            _ => false,
        },
    }
}
