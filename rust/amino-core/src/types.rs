//! Types (SPEC.md §5.3) and custom types (SPEC.md §5.7), including the five built-in custom types.

use std::sync::Arc;

use crate::value::Value;

/// A primitive type.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Prim {
    Int,
    Float,
    Str,
    Bool,
}

impl Prim {
    pub fn name(self) -> &'static str {
        match self {
            Prim::Int => "Int",
            Prim::Float => "Float",
            Prim::Str => "Str",
            Prim::Bool => "Bool",
        }
    }

    pub fn from_name(s: &str) -> Option<Prim> {
        match s {
            "Int" => Some(Prim::Int),
            "Float" => Some(Prim::Float),
            "Str" => Some(Prim::Str),
            "Bool" => Some(Prim::Bool),
            _ => None,
        }
    }

    pub fn is_numeric(self) -> bool {
        matches!(self, Prim::Int | Prim::Float)
    }
}

/// A resolved type: a primitive, a custom type or struct by index, or a list of element types.
#[derive(Clone, Debug, PartialEq)]
pub enum Ty {
    Prim(Prim),
    /// Index into the engine's custom types.
    Custom(usize),
    /// Index into the schema's structs.
    Struct(usize),
    List(Vec<Elem>),
}

/// A type with its `?` marker: the declared type of a field, parameter, result, or list element.
#[derive(Clone, Debug, PartialEq)]
pub struct Elem {
    pub ty: Ty,
    pub optional: bool,
}

impl Elem {
    pub fn required(ty: Ty) -> Self {
        Elem { ty, optional: false }
    }
}

/// A validator for a custom type's values, given a value of its base type.
pub type Validator = Arc<dyn Fn(&Value) -> bool + Send + Sync>;

/// Matches a value against a `pattern` translated to ECMAScript (RFC 9485 §5.3): called with the translated source
/// and the value. Builds without the `regex` feature need one to evaluate records against `pattern` constraints.
#[derive(Clone)]
pub struct PatternMatcher(pub Arc<MatchFn>);

/// The function inside a [`PatternMatcher`]: translated source, then value.
pub type MatchFn = dyn Fn(&str, &str) -> bool + Send + Sync;

impl std::fmt::Debug for PatternMatcher {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("PatternMatcher")
    }
}

/// A custom type registered with an engine (SPEC.md §5.7).
#[derive(Clone)]
pub struct CustomType {
    pub name: String,
    pub base: Prim,
    pub validator: Validator,
}

impl std::fmt::Debug for CustomType {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CustomType").field("name", &self.name).field("base", &self.base).finish()
    }
}

#[cfg(feature = "eval")]
fn str_validator(check: fn(&str) -> bool) -> Validator {
    Arc::new(move |v: &Value| matches!(v, Value::Str(s) if check(s)))
}

#[cfg(not(feature = "eval"))]
fn str_validator(_check: fn(&str) -> bool) -> Validator {
    Arc::new(|_: &Value| true)
}

/// The built-in custom types every engine has (SPEC.md §5.7).
pub fn builtin_custom_types() -> Vec<CustomType> {
    vec![
        CustomType { name: "ipv4".into(), base: Prim::Str, validator: str_validator(is_ipv4) },
        CustomType { name: "ipv6".into(), base: Prim::Str, validator: str_validator(is_ipv6) },
        CustomType { name: "cidr".into(), base: Prim::Str, validator: str_validator(is_cidr) },
        CustomType { name: "email".into(), base: Prim::Str, validator: str_validator(is_email) },
        CustomType { name: "uuid".into(), base: Prim::Str, validator: str_validator(is_uuid) },
    ]
}

/// `dec-octet` of RFC 3986: a decimal 0 to 255 without leading zeros.
fn is_dec_octet(s: &str) -> bool {
    let b = s.as_bytes();
    if b.is_empty() || b.len() > 3 || !b.iter().all(u8::is_ascii_digit) {
        return false;
    }
    if b.len() > 1 && b[0] == b'0' {
        return false;
    }
    s.parse::<u16>().is_ok_and(|v| v <= 255)
}

/// `IPv4address` of RFC 3986 §3.2.2.
pub fn is_ipv4(s: &str) -> bool {
    let parts: Vec<&str> = s.split('.').collect();
    parts.len() == 4 && parts.iter().all(|p| is_dec_octet(p))
}

fn is_h16(s: &str) -> bool {
    !s.is_empty() && s.len() <= 4 && s.bytes().all(|c| c.is_ascii_hexdigit())
}

/// `IPv6address` of RFC 3986 §3.2.2: eight 16-bit pieces, at most one `::`, and an optional trailing IPv4 address.
pub fn is_ipv6(s: &str) -> bool {
    fn pieces(part: &str, allow_v4_tail: bool) -> Option<usize> {
        if part.is_empty() {
            return Some(0);
        }
        let items: Vec<&str> = part.split(':').collect();
        let mut n = 0;
        for (i, it) in items.iter().enumerate() {
            let last = i == items.len() - 1;
            if last && allow_v4_tail && it.contains('.') {
                if !is_ipv4(it) {
                    return None;
                }
                n += 2;
            } else if is_h16(it) {
                n += 1;
            } else {
                return None;
            }
        }
        Some(n)
    }
    match s.find("::") {
        Some(i) => {
            let (head, tail) = (&s[..i], &s[i + 2..]);
            if tail.contains("::") {
                return false;
            }
            match (pieces(head, false), pieces(tail, true)) {
                (Some(h), Some(t)) => h + t <= 7,
                _ => false,
            }
        }
        None => pieces(s, true) == Some(8),
    }
}

fn is_prefix_len(s: &str, max: u32) -> bool {
    let b = s.as_bytes();
    !b.is_empty()
        && b.len() <= 3
        && b.iter().all(u8::is_ascii_digit)
        && !(b.len() > 1 && b[0] == b'0')
        && s.parse::<u32>().is_ok_and(|v| v <= max)
}

/// An address, `/`, and a prefix length without leading zeros (SPEC.md §5.7).
pub fn is_cidr(s: &str) -> bool {
    match s.rsplit_once('/') {
        Some((addr, len)) => (is_ipv4(addr) && is_prefix_len(len, 32)) || (is_ipv6(addr) && is_prefix_len(len, 128)),
        None => false,
    }
}

/// One or more characters that are neither `@` nor White_Space, `@`, the same, `.`, the same (SPEC.md §5.7).
pub fn is_email(s: &str) -> bool {
    let b = s.as_bytes();
    let at = if s.is_ascii() {
        let mut at = None;
        for (i, &c) in b.iter().enumerate() {
            match c {
                b'@' if at.is_none() => at = Some(i),
                b'@' | b'\t'..=b'\r' | b' ' => return false,
                _ => {}
            }
        }
        at
    } else {
        if s.chars().any(char::is_whitespace) || s.bytes().filter(|&c| c == b'@').count() != 1 {
            return false;
        }
        s.bytes().position(|c| c == b'@')
    };
    let Some(at) = at else { return false };
    let domain = &b[at + 1..];
    at > 0 && domain.len() >= 3 && domain[1..domain.len() - 1].contains(&b'.')
}

/// 8-4-4-4-12 hexadecimal digits in either case (RFC 9562 §4).
pub fn is_uuid(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 36
        && b.iter().enumerate().all(|(i, &c)| match i {
            8 | 13 | 18 | 23 => c == b'-',
            _ => c.is_ascii_hexdigit(),
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtins() {
        assert!(is_ipv4("192.168.0.1"));
        assert!(!is_ipv4("192.168.0.01"));
        assert!(!is_ipv4("256.1.1.1"));
        assert!(is_ipv6("::1"));
        assert!(is_ipv6("2001:db8::8a2e:370:7334"));
        assert!(is_ipv6("::ffff:192.0.2.1"));
        assert!(is_ipv6("1:2:3:4:5:6:7:8"));
        assert!(!is_ipv6("1:2:3:4:5:6:7:8:9"));
        assert!(!is_ipv6("1::2::3"));
        assert!(!is_ipv6("12345::"));
        assert!(is_cidr("10.0.0.0/8"));
        assert!(!is_cidr("10.0.0.0/08"));
        assert!(!is_cidr("10.0.0.0/33"));
        assert!(is_cidr("2001:db8::/32"));
        assert!(is_email("a@b.co"));
        assert!(is_email("a@b.c.d"));
        assert!(!is_email("a@b"));
        assert!(!is_email("a b@c.d"));
        assert!(!is_email("a@.d"));
        assert!(!is_email("not-an-email"));
        let reference = |s: &str| {
            let ok = |part: &str| !part.is_empty() && !part.chars().any(|c| c == '@' || c.is_whitespace());
            let Some((local, domain)) = s.split_once('@') else { return false };
            ok(local)
                && !domain.contains('@')
                && domain.char_indices().any(|(i, c)| c == '.' && ok(&domain[..i]) && ok(&domain[i + 1..]))
        };
        for s in [
            "a@b.c",
            "a@b.",
            "a@.b",
            "a@.b.",
            "a@b..c",
            "a@..",
            "a@...",
            "a@b. c",
            "a@b.c d",
            "a@b\u{2003}.c",
            "a@é.é",
            "é@é.é",
            "a@b@c.d",
            "@b.c",
            "a@",
            "a@b",
            "a.b@c",
            " a@b.c",
            "a@b.c ",
            "a@.",
            "a@b.c.",
            "a@\u{85}.c",
            "",
            "a\u{b}@b.c",
            "a@b\u{c}.c",
            "a@b.c\r",
            "a\u{8}@b.c",
            "a@b\u{1f}.c",
            "a@b\u{a0}.c",
            "a\u{2028}@b.c",
            "a@b\u{e}.c",
        ] {
            assert_eq!(is_email(s), reference(s), "{s:?}");
        }
        assert!(is_uuid("123e4567-E89B-12d3-a456-426614174000"));
        assert!(!is_uuid("123e4567e89b12d3a456426614174000"));
    }
}
