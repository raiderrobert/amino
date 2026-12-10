//! Records (SPEC.md §8): the JSON data model, value conformance, constraint checking, and loose validation.

use std::borrow::Cow;
use std::cmp::Ordering;

use crate::literal::Lit;
use crate::schema::{Constraint, Field, Schema};
use crate::types::{Elem, Prim, Ty};
use crate::value::{Value, compare, equal, positive_zero};

/// A number in the JSON data model, read without loss (SPEC.md §8.1).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Number {
    /// The value, when it is an integer from −2^63 to 2^63−1, as `5.0` and `1e3` are.
    pub exact: Option<i64>,
    /// The nearest binary64 value, rounding ties to even; infinite when the number is too large for binary64.
    pub float: f64,
}

const TWO_63: f64 = 9_223_372_036_854_775_808.0;

impl Number {
    pub fn from_i64(v: i64) -> Number {
        Number { exact: Some(v), float: v as f64 }
    }

    /// A native binary64 value: it is exactly an integer when it has no fractional part.
    pub fn from_f64(v: f64) -> Number {
        let exact = (v.is_finite() && v.fract() == 0.0 && (-TWO_63..TWO_63).contains(&v)).then_some(v as i64);
        Number { exact, float: v }
    }

    /// The exact value of a JSON number as written, such as `9007199254740993`, `5.0`, or `1e400`.
    pub fn parse(text: &str) -> Option<Number> {
        let float = text.parse::<f64>().ok()?;
        Some(Number { exact: exact_integer(text), float })
    }
}

/// The value of decimal number text when it is an integer in the `Int` range.
fn exact_integer(text: &str) -> Option<i64> {
    let (negative, rest) = match text.strip_prefix('-') {
        Some(r) => (true, r),
        None => (false, text),
    };
    let (mantissa, exp_text) = match rest.find(['e', 'E']) {
        Some(i) => (&rest[..i], Some(&rest[i + 1..])),
        None => (rest, None),
    };
    let (int, frac) = mantissa.split_once('.').unwrap_or((mantissa, ""));
    let digits: Vec<u8> = int.bytes().chain(frac.bytes()).collect();
    let Some(first) = digits.iter().position(|&d| d != b'0') else { return Some(0) };
    let exp = match exp_text {
        Some(t) => t.parse::<i64>().ok()?,
        None => 0,
    };
    let last = digits.iter().rposition(|&d| d != b'0').expect("a nonzero digit");
    let point = (int.len() as i64).checked_add(exp)?;
    if last as i64 >= point || point - first as i64 > 19 {
        return None;
    }
    let mut value: i128 = 0;
    for i in first as i64..point {
        let d = digits.get(i as usize).map_or(0, |&d| i128::from(d - b'0'));
        value = value * 10 + d;
    }
    if negative {
        value = -value;
    }
    i64::try_from(value).ok()
}

/// A value in the JSON data model (RFC 8259), as a record or part of one.
#[derive(Clone, Debug, PartialEq)]
pub enum Json {
    Null,
    Bool(bool),
    Number(Number),
    Str(String),
    /// A string that is not a sequence of Unicode scalar values, such as one with an unpaired surrogate. It
    /// conforms to no type (SPEC.md §8.2).
    NotScalar,
    /// A host value with no form in the JSON data model, such as a Python object a binding cannot read. It conforms
    /// to no type, and in an undeclared field it is ignored like any other value (SPEC.md §8.1).
    Opaque,
    Array(Vec<Json>),
    Object(Vec<(String, Json)>),
}

impl Json {
    pub fn int(v: i64) -> Json {
        Json::Number(Number::from_i64(v))
    }

    pub fn float(v: f64) -> Json {
        Json::Number(Number::from_f64(v))
    }

    /// The value of `key` in an object; the last one wins when a key repeats.
    pub fn get(&self, key: &str) -> Option<&Json> {
        match self {
            Json::Object(entries) => entries.iter().rev().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }
}

#[cfg(feature = "json")]
impl Json {
    /// Parses JSON text, reading numbers exactly and unpaired surrogate escapes as [`Json::NotScalar`].
    pub fn parse(text: &str) -> Result<Json, String> {
        crate::json::parse(text)
    }
}

/// A field's dotted path during validation, kept as links to its parents so that it is written out only when a
/// warning needs it.
struct FieldPath<'a> {
    parent: Option<&'a FieldPath<'a>>,
    name: &'a str,
}

impl std::fmt::Display for FieldPath<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if let Some(parent) = self.parent {
            write!(f, "{parent}.")?;
        }
        f.write_str(self.name)
    }
}

/// A record after validation by one engine: top-level field values in schema order, `None` where the path is
/// missing. It is bound to that engine, and every other engine refuses it, since its values were checked against
/// that engine's schema, constraints, and mode.
#[derive(Clone, Debug, PartialEq)]
pub struct Record {
    pub(crate) engine: u64,
    pub(crate) fields: Vec<Option<Value>>,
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

impl Schema {
    /// Validates a record in loose mode (SPEC.md §8.5): each innermost non-conforming field path becomes missing
    /// and is named in the returned warnings. A record conforms when there are no warnings.
    pub(crate) fn validate_fields(&self, record: &Json) -> (Vec<Option<Value>>, Vec<String>) {
        let mut warnings = Vec::new();
        let (fields, _) =
            self.object_fields(&self.fields, &mut |_, f| record.get(&f.name).map(Cow::Borrowed), None, &mut warnings);
        (fields, warnings)
    }

    /// The slots [`crate::wire::Reader::record`] reads a record of this schema into.
    #[cfg(feature = "eval")]
    pub(crate) fn layout(&self) -> crate::wire::Layout<'_> {
        let mut width = self.fields.len();
        let nested = self
            .fields
            .iter()
            .map(|f| match f.ty.ty {
                Ty::Struct(s) => {
                    let names: Vec<&str> = self.structs[s].fields.iter().map(|f| f.name.as_str()).collect();
                    width += names.len();
                    Some((width - names.len(), names))
                }
                _ => None,
            })
            .collect();
        crate::wire::Layout { width, nested }
    }

    /// Like `validate_fields`, for a record read into `slots` as `layout` describes them. Takes the values out of
    /// `slots`.
    #[cfg(feature = "eval")]
    pub(crate) fn validate_slots(
        &self,
        layout: &crate::wire::Layout<'_>,
        slots: &mut [Option<Json>],
    ) -> (Vec<Option<Value>>, Vec<String>) {
        let mut warnings = Vec::new();
        let (top, nested) = slots.split_at_mut(self.fields.len());
        let base = self.fields.len();
        let values = self
            .fields
            .iter()
            .zip(top.iter_mut())
            .zip(&layout.nested)
            .map(|((f, slot), layout)| {
                let path = FieldPath { parent: None, name: &f.name };
                match (slot.take(), layout, &f.ty.ty) {
                    (Some(Json::Object(_)), Some((start, names)), &Ty::Struct(s)) => {
                        let fields = &mut nested[start - base..start - base + names.len()];
                        let (values, whole) = self.object_fields(
                            &self.structs[s].fields,
                            &mut |j, _| fields[j].take().map(Cow::Owned),
                            Some(&path),
                            &mut warnings,
                        );
                        Some(if whole { Value::Struct(s, values) } else { Value::Incomplete(s, values) })
                    }
                    (v, _, _) => self.loose_field(f, v.map(Cow::Owned), &path, &mut warnings),
                }
            })
            .collect();
        (values, warnings)
    }

    /// The values of an object's declared fields, which `get` finds by position and field, and whether every
    /// required field kept a value whole. `parent` is the path of the object, None for the record itself; a field's
    /// path is written out only for a warning.
    fn object_fields<'j>(
        &self,
        fields: &[Field],
        get: &mut dyn FnMut(usize, &Field) -> Option<Cow<'j, Json>>,
        parent: Option<&FieldPath<'_>>,
        warnings: &mut Vec<String>,
    ) -> (Vec<Option<Value>>, bool) {
        let mut whole = true;
        let values = fields
            .iter()
            .enumerate()
            .map(|(i, f)| {
                let path = FieldPath { parent, name: &f.name };
                let v = self.loose_field(f, get(i, f), &path, warnings);
                if !f.ty.optional && matches!(v, None | Some(Value::Incomplete(..))) {
                    whole = false;
                }
                v
            })
            .collect();
        (values, whole)
    }

    fn loose_field(
        &self,
        f: &Field,
        v: Option<Cow<'_, Json>>,
        path: &FieldPath<'_>,
        warnings: &mut Vec<String>,
    ) -> Option<Value> {
        let v = match v {
            None | Some(Cow::Borrowed(Json::Null) | Cow::Owned(Json::Null)) => {
                if !f.ty.optional {
                    warnings.push(path.to_string());
                }
                return None;
            }
            Some(v) => v,
        };
        if let Ty::Struct(s) = f.ty.ty {
            return match &*v {
                obj @ Json::Object(_) => {
                    let (fields, whole) = self.object_fields(
                        &self.structs[s].fields,
                        &mut |_, f| obj.get(&f.name).map(Cow::Borrowed),
                        Some(path),
                        warnings,
                    );
                    Some(if whole { Value::Struct(s, fields) } else { Value::Incomplete(s, fields) })
                }
                _ => {
                    warnings.push(path.to_string());
                    None
                }
            };
        }
        let conformed = match (v, &f.ty.ty) {
            (Cow::Owned(Json::Str(s)), Ty::Prim(Prim::Str)) => Some(Value::Str(s)),
            (Cow::Owned(Json::Str(s)), Ty::Custom(i)) if self.custom_types[*i].base == Prim::Str => {
                let val = Value::Str(s);
                (self.custom_types[*i].validator)(&val).then_some(val)
            }
            (v, ty) => self.conform(&v, ty),
        };
        match conformed {
            Some(val) if self.constraints_hold(&val, &f.constraints) => Some(val),
            _ => {
                warnings.push(path.to_string());
                None
            }
        }
    }

    /// The value of `v` as type `ty` when it conforms (SPEC.md §8.2), constraints of nested struct fields included.
    pub fn conform(&self, v: &Json, ty: &Ty) -> Option<Value> {
        self.conform_with(v, ty, true)
    }

    /// The value of `v` as type `ty` when it conforms to the type alone, without the constraints of nested struct
    /// fields: how SPEC.md §9.5 checks a function's result.
    pub fn conform_unconstrained(&self, v: &Json, ty: &Ty) -> Option<Value> {
        self.conform_with(v, ty, false)
    }

    fn conform_with(&self, v: &Json, ty: &Ty, constraints: bool) -> Option<Value> {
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
                        out.push(self.conform_elem(item, elems, constraints)?);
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
                                let val = self.conform_with(fv, &f.ty.ty, constraints)?;
                                if constraints && !self.constraints_hold(&val, &f.constraints) {
                                    return None;
                                }
                                out.push(Some(val));
                            }
                        }
                    }
                    Some(Value::Struct(*s, out))
                }
                _ => None,
            },
        }
    }

    /// One list element: its value under the first element type it conforms to, in the order written; null
    /// conforms only to an optional element type (SPEC.md §8.2).
    fn conform_elem(&self, item: &Json, elems: &[Elem], constraints: bool) -> Option<Option<Value>> {
        if matches!(item, Json::Null) {
            return elems.iter().any(|e| e.optional).then_some(None);
        }
        elems.iter().find_map(|e| self.conform_with(item, &e.ty, constraints)).map(Some)
    }

    /// Whether a constraint holds for a present value (SPEC.md §5.6).
    fn constraint_holds(&self, val: &Value, c: &Constraint) -> bool {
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
            #[cfg(feature = "eval")]
            Constraint::Pattern(p) => matches!(val, Value::Str(s) if p.is_match(s)),
            Constraint::OneOf(options) => options.iter().any(|o| self.data_equal(Some(val), Some(&lit_value(o)))),
            Constraint::Const(l) => self.data_equal(Some(val), Some(&lit_value(l))),
            Constraint::MinItems(n) => items(val).is_some_and(|l| l >= *n),
            Constraint::MaxItems(n) => items(val).is_some_and(|l| l <= *n),
            Constraint::Unique(false) => true,
            Constraint::Unique(true) => match val {
                Value::List(xs) => xs
                    .iter()
                    .enumerate()
                    .all(|(i, a)| xs[i + 1..].iter().all(|b| !self.data_equal(a.as_ref(), b.as_ref()))),
                _ => false,
            },
        }
    }

    /// Data equality (SPEC.md §5.6), for `oneOf`, `const`, and `unique`: as [`crate::value::data_equal`], except
    /// that values of different structs are equal when every field name either has is missing from both or holds
    /// equal values in both.
    pub fn data_equal(&self, a: Option<&Value>, b: Option<&Value>) -> bool {
        match (a, b) {
            (None, None) => true,
            (Some(Value::List(x)), Some(Value::List(y))) => {
                x.len() == y.len() && x.iter().zip(y).all(|(p, q)| self.data_equal(p.as_ref(), q.as_ref()))
            }
            (Some(Value::Struct(i, x)), Some(Value::Struct(j, y))) => {
                let (Some(left), Some(right)) = (self.structs.get(*i), self.structs.get(*j)) else { return false };
                if x.len() != left.fields.len() || y.len() != right.fields.len() {
                    return false;
                }
                let from_left =
                    left.fields.iter().zip(x).all(|(f, v)| {
                        self.data_equal(v.as_ref(), right.field(&f.name).and_then(|(k, _)| y[k].as_ref()))
                    });
                from_left && right.fields.iter().zip(y).all(|(f, v)| left.field(&f.name).is_some() || v.is_none())
            }
            (Some(a), Some(b)) => equal(a, b),
            _ => false,
        }
    }

    /// Whether every constraint holds for a present value (SPEC.md §8.3).
    pub fn constraints_hold(&self, val: &Value, constraints: &[Constraint]) -> bool {
        constraints.iter().all(|c| self.constraint_holds(val, c))
    }

    /// A value converted to a declared type, as a function argument or result is (SPEC.md §9.5 steps 4 and 6): an
    /// `Int` becomes a `Float` where one is declared, a `Float` with no fractional part in the `Int` range becomes
    /// an `Int` (§8.2), negative zero becomes positive zero, list elements take the first union member they conform
    /// to, and custom type validators run.
    /// `None` when the value does not conform, without constraints.
    pub fn convert(&self, val: &Value, ty: &Ty) -> Option<Value> {
        match (ty, val) {
            (Ty::Prim(Prim::Int), Value::Float(f)) => Number::from_f64(*f).exact.map(Value::Int),
            (Ty::Prim(Prim::Int), Value::Int(_))
            | (Ty::Prim(Prim::Str), Value::Str(_))
            | (Ty::Prim(Prim::Bool), Value::Bool(_)) => Some(val.clone()),
            (Ty::Prim(Prim::Float), Value::Float(f)) if f.is_finite() => Some(Value::Float(positive_zero(*f))),
            (Ty::Prim(Prim::Float), Value::Int(i)) => Some(Value::Float(*i as f64)),
            (Ty::Custom(i), v) => {
                let ct = &self.custom_types[*i];
                let converted = self.convert(v, &Ty::Prim(ct.base))?;
                (ct.validator)(&converted).then_some(converted)
            }
            (Ty::List(elems), Value::List(items)) => {
                let mut out = Vec::with_capacity(items.len());
                for it in items {
                    out.push(match it {
                        None if elems.iter().any(|e| e.optional) => None,
                        None => return None,
                        Some(v) => Some(elems.iter().find_map(|e| self.convert(v, &e.ty))?),
                    });
                }
                Some(Value::List(out))
            }
            (Ty::Struct(s), Value::Struct(from, fields)) => {
                let (source, target) = (self.structs.get(*from)?, self.structs.get(*s)?);
                if fields.len() != source.fields.len() {
                    return None;
                }
                let mut out = Vec::with_capacity(target.fields.len());
                for f in &target.fields {
                    let v = source.field(&f.name).and_then(|(i, _)| fields[i].as_ref());
                    out.push(match v {
                        None if f.ty.optional => None,
                        None => return None,
                        Some(v) => Some(self.convert(v, &f.ty.ty)?),
                    });
                }
                Some(Value::Struct(*s, out))
            }
            _ => None,
        }
    }
}

fn conform_prim(v: &Json, p: Prim) -> Option<Value> {
    match (p, v) {
        (Prim::Int, Json::Number(n)) => n.exact.map(Value::Int),
        (Prim::Float, Json::Number(n)) if n.float.is_finite() => Some(Value::Float(positive_zero(n.float))),
        (Prim::Str, Json::Str(s)) => Some(Value::Str(s.clone())),
        (Prim::Bool, Json::Bool(b)) => Some(Value::Bool(*b)),
        _ => None,
    }
}

fn cmp_lit(val: &Value, l: &Lit) -> Option<Ordering> {
    compare(val, &lit_value(l))
}

#[cfg(test)]
mod tests {
    use super::Number;

    #[test]
    fn json_numbers_are_read_exactly() {
        let exact = |t: &str| Number::parse(t).unwrap().exact;
        assert_eq!(exact("9007199254740993"), Some(9_007_199_254_740_993));
        assert_eq!(exact("5.0"), Some(5));
        assert_eq!(exact("1e3"), Some(1000));
        assert_eq!(exact("1.5"), None);
        assert_eq!(exact("9223372036854775807"), Some(i64::MAX));
        assert_eq!(exact("-9223372036854775808"), Some(i64::MIN));
        assert_eq!(exact("9223372036854775808"), None);
        assert_eq!(exact("1e400"), None);
        assert_eq!(exact("-0.0"), Some(0));
        assert_eq!(exact("120e-1"), Some(12));
        assert_eq!(exact("125e-1"), None);
        assert_eq!(exact("0.000"), Some(0));
        assert!(Number::parse("1e400").unwrap().float.is_infinite());
        assert_eq!(Number::parse("9007199254740993").unwrap().float, 9_007_199_254_740_992.0);
    }
}
