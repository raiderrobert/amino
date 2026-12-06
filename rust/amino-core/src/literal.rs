//! Literal values (SPEC.md §4.4), used in expressions and in schema constraint values.

use std::fmt;

/// A literal as written: `Int` and `Float` are already range-checked.
#[derive(Clone, Debug, PartialEq)]
pub enum Lit {
    Int(i64),
    Float(f64),
    Str(String),
    Bool(bool),
    List(Vec<Lit>),
}

impl Lit {
    /// The name of the literal's primitive type, or `List` for a list literal.
    pub fn kind(&self) -> &'static str {
        match self {
            Lit::Int(_) => "Int",
            Lit::Float(_) => "Float",
            Lit::Str(_) => "Str",
            Lit::Bool(_) => "Bool",
            Lit::List(_) => "List",
        }
    }

    pub fn is_number(&self) -> bool {
        matches!(self, Lit::Int(_) | Lit::Float(_))
    }
}

impl fmt::Display for Lit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Lit::Int(v) => write!(f, "{v}"),
            Lit::Float(v) => {
                let s = format!("{v}");
                if s.contains('.') { f.write_str(&s) } else { write!(f, "{s}.0") }
            }
            Lit::Str(s) => write!(f, "'{s}'"),
            Lit::Bool(b) => write!(f, "{b}"),
            Lit::List(items) => {
                f.write_str("[")?;
                for (i, it) in items.iter().enumerate() {
                    if i > 0 {
                        f.write_str(", ")?;
                    }
                    write!(f, "{it}")?;
                }
                f.write_str("]")
            }
        }
    }
}
