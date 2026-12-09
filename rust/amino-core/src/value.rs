//! Runtime values and the comparisons of SPEC.md §9.4.

use std::cmp::Ordering;

/// A value of some Amino type. A list element or struct field that is null or missing is `None`.
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Int(i64),
    Float(f64),
    Str(String),
    Bool(bool),
    List(Vec<Option<Value>>),
    /// A value of the struct with this index in the schema: its fields in declaration order.
    Struct(usize, Vec<Option<Value>>),
    /// A struct value in a validated record one of whose required fields was made missing (SPEC.md §8.5). Its
    /// fields keep their values through their own field paths, but referenced as a whole it is missing.
    Incomplete(usize, Vec<Option<Value>>),
}

/// A `Float` value with negative zero replaced by positive zero: SPEC.md §8.2 gives `Float` one zero.
#[inline]
pub fn positive_zero(f: f64) -> f64 {
    if f == 0.0 { 0.0 } else { f }
}

/// Compares an `i64` with a finite `f64` by exact mathematical value, without rounding either.
pub fn cmp_int_float(i: i64, f: f64) -> Ordering {
    const TWO_63: f64 = 9_223_372_036_854_775_808.0;
    if f >= TWO_63 {
        return Ordering::Less;
    }
    if f < -TWO_63 {
        return Ordering::Greater;
    }
    let t = f.trunc();
    let ti = t as i64;
    match i.cmp(&ti) {
        Ordering::Equal => {
            let frac = f - t;
            if frac > 0.0 {
                Ordering::Less
            } else if frac < 0.0 {
                Ordering::Greater
            } else {
                Ordering::Equal
            }
        }
        o => o,
    }
}

/// Orders two numbers by exact value. `None` when either value is not a number.
pub fn cmp_numbers(a: &Value, b: &Value) -> Option<Ordering> {
    Some(match (a, b) {
        (Value::Int(x), Value::Int(y)) => x.cmp(y),
        (Value::Float(x), Value::Float(y)) => x.partial_cmp(y)?,
        (Value::Int(x), Value::Float(y)) => cmp_int_float(*x, *y),
        (Value::Float(x), Value::Int(y)) => cmp_int_float(*y, *x).reverse(),
        _ => return None,
    })
}

/// Orders two comparable values (SPEC.md §9.4). Strings order by scalar value, which is UTF-8 byte order.
pub fn compare(a: &Value, b: &Value) -> Option<Ordering> {
    match (a, b) {
        (Value::Str(x), Value::Str(y)) => Some(x.as_bytes().cmp(y.as_bytes())),
        (Value::Bool(x), Value::Bool(y)) => Some(x.cmp(y)),
        _ => cmp_numbers(a, b),
    }
}

/// Data equality (SPEC.md §5.6) without a schema: null equals null, numbers by mathematical value, lists element by
/// element, values of the same struct field by field, and values of different kinds never. [`crate::schema::Schema`]
/// compares values of different structs by their field names.
pub fn data_equal(a: Option<&Value>, b: Option<&Value>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => equal(a, b),
        _ => false,
    }
}

/// Equality of present values: SPEC.md §9.4 for primitives, and data equality (SPEC.md §5.6) for lists and structs.
pub fn equal(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::List(x), Value::List(y)) => {
            x.len() == y.len() && x.iter().zip(y).all(|(p, q)| data_equal(p.as_ref(), q.as_ref()))
        }
        (Value::Struct(i, x), Value::Struct(j, y)) => {
            i == j && x.len() == y.len() && x.iter().zip(y).all(|(p, q)| data_equal(p.as_ref(), q.as_ref()))
        }
        _ => compare(a, b) == Some(Ordering::Equal),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_numeric_comparison() {
        assert_eq!(cmp_int_float(i64::MAX, 9_223_372_036_854_775_808.0), Ordering::Less);
        assert_eq!(cmp_int_float(9_007_199_254_740_993, 9_007_199_254_740_992.0), Ordering::Greater);
        assert_eq!(cmp_int_float(100, 100.0), Ordering::Equal);
        assert_eq!(cmp_int_float(-1, -0.5), Ordering::Less);
        assert_eq!(cmp_int_float(0, -0.5), Ordering::Greater);
        assert_eq!(cmp_int_float(i64::MIN, -9_223_372_036_854_775_808.0), Ordering::Equal);
        assert_eq!(cmp_int_float(0, -0.0), Ordering::Equal);
    }

    #[test]
    fn strings_order_by_scalar_value() {
        let a = Value::Str("\u{fffd}".into());
        let b = Value::Str("\u{1f600}".into());
        assert_eq!(compare(&a, &b), Some(Ordering::Less));
    }
}
