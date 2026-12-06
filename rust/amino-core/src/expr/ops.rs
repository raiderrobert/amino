//! Operator sets (SPEC.md §6.3–§6.5): the built-in operators, custom operator registration, presets, and the
//! precedence levels of the derived grammar.

use crate::error::{Code, Error, Result};
use crate::lex::{is_name, is_reserved};

/// A built-in operator.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Op {
    Or,
    And,
    Not,
    Eq,
    Ne,
    Lt,
    Gt,
    Le,
    Ge,
    In,
    NotIn,
    Contains,
}

impl Op {
    pub fn token(self) -> &'static str {
        match self {
            Op::Or => "or",
            Op::And => "and",
            Op::Not => "not",
            Op::Eq => "=",
            Op::Ne => "!=",
            Op::Lt => "<",
            Op::Gt => ">",
            Op::Le => "<=",
            Op::Ge => ">=",
            Op::In => "in",
            Op::NotIn => "not in",
            Op::Contains => "contains",
        }
    }

    fn bit(self) -> u16 {
        1 << (self as u16)
    }

    /// The built-in operator with this token, if any.
    pub fn from_token(token: &str) -> Option<Op> {
        BUILTIN.iter().find(|(op, _, _)| op.token() == token).map(|(op, _, _)| *op)
    }
}

/// How an operator is written and groups.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fixity {
    Prefix,
    InfixLeft,
    InfixRight,
    InfixNone,
}

impl Fixity {
    pub fn is_prefix(self) -> bool {
        self == Fixity::Prefix
    }
}

/// The standard operator set: the infix and prefix rows of SPEC.md §6.3, as data.
pub const BUILTIN: [(Op, Fixity, u32); 12] = [
    (Op::Or, Fixity::InfixLeft, 10),
    (Op::And, Fixity::InfixLeft, 20),
    (Op::Not, Fixity::Prefix, 30),
    (Op::Eq, Fixity::InfixNone, 40),
    (Op::Ne, Fixity::InfixNone, 40),
    (Op::Lt, Fixity::InfixNone, 40),
    (Op::Gt, Fixity::InfixNone, 40),
    (Op::Le, Fixity::InfixNone, 40),
    (Op::Ge, Fixity::InfixNone, 40),
    (Op::In, Fixity::InfixNone, 40),
    (Op::NotIn, Fixity::InfixNone, 40),
    (Op::Contains, Fixity::InfixNone, 40),
];

/// The binding power of the comparison level, where the presence tests sit (SPEC.md §6.7).
pub const PRESENCE_BINDING_POWER: u32 = 40;

const SYMBOL_ALPHABET: &str = "!#&;<=>\\^|~";

/// A custom operator definition (SPEC.md §6.5), with its types still written as text.
#[derive(Clone, Debug, PartialEq)]
pub struct OperatorDef {
    pub token: String,
    pub fixity: Fixity,
    pub binding_power: u32,
    /// Type text for each operand, as in schema text: `Int`, `ipv4`, `List[Str]`.
    pub input_types: Vec<String>,
    pub result_type: String,
}

/// One operator token at one fixity, with every definition registered for it.
#[derive(Clone, Debug)]
pub struct TokenEntry {
    pub text: String,
    pub fixity: Fixity,
    pub binding_power: u32,
    pub builtin: Option<Op>,
    /// Indexes into the engine's custom operators, in registration order.
    pub customs: Vec<usize>,
}

/// How a token is matched in the derived grammar.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Matcher {
    /// A symbol, refused when the text continues into a longer symbol token that is not in the same choice.
    Symbol { text: String, refuse: Vec<String> },
    /// `'t' !id_cont`; a custom prefix keyword also has `!'('`.
    Keyword { text: String, not_before_paren: bool },
    /// `'not' S 'in' !id_cont`.
    NotIn,
}

/// One level of the derived grammar: `level_k` of SPEC.md §6.5.
#[derive(Clone, Debug)]
pub struct Level {
    pub fixity: Fixity,
    pub binding_power: u32,
    /// The ordered choice `op_k` or `pre_k`: each matcher with the index of its token entry.
    pub tokens: Vec<(Matcher, usize)>,
    /// Whether the level has the `s presence` alternative (binding power 40).
    pub presence: bool,
}

/// An engine's operator set: its token entries and the levels of its grammar.
#[derive(Clone, Debug)]
pub struct OperatorSet {
    pub entries: Vec<TokenEntry>,
    pub levels: Vec<Level>,
}

fn conflict(msg: impl Into<String>) -> Error {
    Error::new(Code::OperatorConflict, msg)
}

/// Checks a custom operator against SPEC.md §6.5 and the definitions registered before it. Rule 5's comparison of
/// input types needs the schema to resolve them, so the engine makes it when it is built.
pub fn check_registration(def: &OperatorDef, earlier: &[OperatorDef]) -> Result<()> {
    let t = def.token.as_str();
    let builtin = Op::from_token(t);
    let symbol = !t.is_empty() && t.chars().count() <= 3 && t.chars().all(|c| SYMBOL_ALPHABET.contains(c));
    if builtin.is_none() && !symbol && !is_name(t) {
        return Err(Error::new(
            Code::Config,
            format!("\"{t}\" is not a keyword, a built-in operator token, or a symbol"),
        ));
    }
    if (is_reserved(t) && builtin.is_none()) || t == "is" {
        return Err(conflict(format!("\"{t}\" is reserved and cannot be a custom operator token")));
    }
    if def.binding_power == 0 {
        return Err(Error::new(Code::Config, "binding power must be positive"));
    }
    let arity = if def.fixity.is_prefix() { 1 } else { 2 };
    if def.input_types.len() != arity {
        return Err(Error::new(Code::Config, format!("\"{t}\" needs {arity} input types")));
    }
    if def.input_types.iter().chain([&def.result_type]).any(|ty| ty.trim_end().ends_with('?')) {
        return Err(Error::new(Code::Config, format!("the types of \"{t}\" cannot be optional")));
    }
    if let Some(op) = builtin {
        let (_, fixity, bp) = BUILTIN.iter().find(|(o, _, _)| *o == op).expect("built-in");
        if def.fixity.is_prefix() != fixity.is_prefix() {
            return Err(conflict(format!("\"{t}\" is a built-in operator with another fixity")));
        }
        if def.fixity != *fixity || def.binding_power != *bp {
            return Err(conflict(format!(
                "\"{t}\" is a built-in operator with another binding power or associativity"
            )));
        }
    }
    let all: Vec<(Fixity, u32)> =
        BUILTIN.iter().map(|(_, f, bp)| (*f, *bp)).chain(earlier.iter().map(|d| (d.fixity, d.binding_power))).collect();
    for (fixity, bp) in all {
        if bp == def.binding_power && fixity != def.fixity {
            return Err(conflict(format!(
                "\"{t}\" has binding power {bp}, which another operator uses with another fixity or associativity"
            )));
        }
    }
    for d in earlier.iter().filter(|d| d.token == def.token && d.fixity.is_prefix() == def.fixity.is_prefix()) {
        if d.binding_power != def.binding_power || d.fixity != def.fixity {
            return Err(conflict(format!("\"{t}\" is already registered with another binding power or associativity")));
        }
    }
    Ok(())
}

/// Builds the operator set for the built-in operators and the custom definitions, in registration order.
pub fn operator_set(customs: &[OperatorDef]) -> OperatorSet {
    let mut entries: Vec<TokenEntry> = BUILTIN
        .iter()
        .map(|(op, fixity, bp)| TokenEntry {
            text: op.token().to_owned(),
            fixity: *fixity,
            binding_power: *bp,
            builtin: Some(*op),
            customs: Vec::new(),
        })
        .collect();
    for (i, d) in customs.iter().enumerate() {
        match entries.iter_mut().find(|e| e.text == d.token && e.fixity.is_prefix() == d.fixity.is_prefix()) {
            Some(e) => e.customs.push(i),
            None => entries.push(TokenEntry {
                text: d.token.clone(),
                fixity: d.fixity,
                binding_power: d.binding_power,
                builtin: None,
                customs: vec![i],
            }),
        }
    }
    let levels = derive_levels(&entries);
    OperatorSet { entries, levels }
}

/// Whether a token is a symbol: every character is in the alphabet of SPEC.md §6.5. A token of name characters,
/// such as `_` or `_1`, is a keyword.
pub fn is_symbol(text: &str) -> bool {
    !text.is_empty() && text.chars().all(|c| SYMBOL_ALPHABET.contains(c))
}

/// Derives the levels of SPEC.md §6.5, lowest binding power first, with each level's tokens in the order §6.5
/// gives: symbols longest first, then keywords, `not in` before `in`.
pub fn derive_levels(entries: &[TokenEntry]) -> Vec<Level> {
    let mut bps: Vec<u32> = Vec::new();
    for e in entries {
        if let Err(at) = bps.binary_search(&e.binding_power) {
            bps.insert(at, e.binding_power);
        }
    }
    let symbols: Vec<&str> = entries.iter().map(|e| e.text.as_str()).filter(|t| is_symbol(t)).collect();
    bps.into_iter()
        .map(|bp| {
            let members: Vec<(usize, &TokenEntry)> =
                entries.iter().enumerate().filter(|(_, e)| e.binding_power == bp).collect();
            let fixity = members[0].1.fixity;
            let in_choice: Vec<&str> = members.iter().map(|(_, e)| e.text.as_str()).collect();
            let mut tokens: Vec<((u8, usize, usize), Matcher, usize)> = Vec::new();
            for (i, e) in &members {
                let t = e.text.as_str();
                let (key, matcher) = if t == "not in" {
                    ((1, 0, 0), Matcher::NotIn)
                } else if is_symbol(t) {
                    let refuse = symbols
                        .iter()
                        .filter(|u| u.len() > t.len() && u.starts_with(t) && !in_choice.contains(u))
                        .map(|u| u[t.len()..].to_owned())
                        .collect();
                    ((0, usize::MAX - t.len(), *i), Matcher::Symbol { text: t.to_owned(), refuse })
                } else {
                    let custom_prefix = e.builtin.is_none() && fixity.is_prefix();
                    ((2, 0, *i), Matcher::Keyword { text: t.to_owned(), not_before_paren: custom_prefix })
                };
                let at = tokens.partition_point(|(k, _, _)| *k <= key);
                tokens.insert(at, (key, matcher, *i));
            }
            Level {
                fixity,
                binding_power: bp,
                tokens: tokens.into_iter().map(|(_, m, i)| (m, i)).collect(),
                presence: bp == PRESENCE_BINDING_POWER,
            }
        })
        .collect()
}

/// Which built-in operators an engine enables (SPEC.md §6.4).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Preset(u16);

impl Preset {
    pub fn standard() -> Self {
        Preset(BUILTIN.iter().fold(0, |m, (op, _, _)| m | op.bit()))
    }

    pub fn minimal() -> Self {
        Preset(Op::And.bit() | Op::Or.bit() | Op::Not.bit())
    }

    /// An explicit list of operator tokens, plus `and`, `or`, and `not`.
    pub fn list<S: AsRef<str>>(tokens: &[S]) -> Result<Self> {
        let mut p = Self::minimal();
        for t in tokens {
            let t = t.as_ref();
            match Op::from_token(t) {
                Some(op) => p.0 |= op.bit(),
                None => return Err(Error::new(Code::Config, format!("\"{t}\" is not a built-in operator"))),
            }
        }
        Ok(p)
    }

    /// `standard`, `minimal`, or an error.
    pub fn named(name: &str) -> Result<Self> {
        match name {
            "standard" => Ok(Self::standard()),
            "minimal" => Ok(Self::minimal()),
            _ => Err(Error::new(Code::Config, format!("unknown operator preset \"{name}\""))),
        }
    }

    pub fn enables(self, op: Op) -> bool {
        self.0 & op.bit() != 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn standard_levels_match_rules_peg() {
        let set = operator_set(&[]);
        let shape: Vec<(Fixity, bool, Vec<&str>)> = set
            .levels
            .iter()
            .map(|l| (l.fixity, l.presence, l.tokens.iter().map(|(_, i)| set.entries[*i].text.as_str()).collect()))
            .collect();
        assert_eq!(
            shape,
            vec![
                (Fixity::InfixLeft, false, vec!["or"]),
                (Fixity::InfixLeft, false, vec!["and"]),
                (Fixity::Prefix, false, vec!["not"]),
                (Fixity::InfixNone, true, vec!["!=", "<=", ">=", "=", "<", ">", "not in", "in", "contains"]),
            ]
        );
    }

    fn def(token: &str, fixity: Fixity, bp: u32, types: &[&str]) -> OperatorDef {
        OperatorDef {
            token: token.into(),
            fixity,
            binding_power: bp,
            input_types: types.iter().map(|t| t.to_string()).collect(),
            result_type: "Bool".into(),
        }
    }

    #[test]
    fn registration_conflicts() {
        let code = |d: OperatorDef, earlier: &[OperatorDef]| check_registration(&d, earlier).err().map(|e| e.code);
        assert_eq!(code(def("true", Fixity::InfixNone, 40, &["Int", "Int"]), &[]), Some(Code::OperatorConflict));
        assert_eq!(code(def("is", Fixity::InfixNone, 40, &["Int", "Int"]), &[]), Some(Code::OperatorConflict));
        assert_eq!(code(def("AND", Fixity::InfixLeft, 20, &["Int", "Int"]), &[]), Some(Code::OperatorConflict));
        assert_eq!(code(def("<", Fixity::InfixLeft, 40, &["Int", "Int"]), &[]), Some(Code::OperatorConflict));
        assert_eq!(code(def("<", Fixity::InfixNone, 40, &["Bool", "Bool"]), &[]), None);
        assert_eq!(code(def("near", Fixity::InfixLeft, 40, &["Int", "Int"]), &[]), Some(Code::OperatorConflict));
        assert_eq!(code(def("near", Fixity::Prefix, 10, &["Int"]), &[]), Some(Code::OperatorConflict));
        let first = def("|", Fixity::InfixLeft, 60, &["Int", "Int"]);
        assert_eq!(
            code(def("|", Fixity::InfixLeft, 70, &["Str", "Str"]), std::slice::from_ref(&first)),
            Some(Code::OperatorConflict)
        );
        assert_eq!(code(def("|", Fixity::InfixLeft, 60, &["Str", "Str"]), std::slice::from_ref(&first)), None);
        assert_eq!(code(def("+", Fixity::InfixLeft, 60, &["Int", "Int"]), &[]), Some(Code::Config));
        assert_eq!(code(def("$", Fixity::Prefix, 60, &["Int"]), &[]), Some(Code::Config));
        assert_eq!(code(def("_", Fixity::Prefix, 60, &["Int"]), &[]), None);
        assert!(!is_symbol("_") && !is_symbol("_1") && is_symbol("~") && is_symbol("<=>"));
    }

    #[test]
    fn name_tokens_are_keywords() {
        let set =
            operator_set(&[def("_", Fixity::Prefix, 50, &["Int"]), def("_1", Fixity::InfixLeft, 60, &["Int", "Int"])]);
        let matchers: Vec<&Matcher> = set.levels.iter().flat_map(|l| l.tokens.iter().map(|(m, _)| m)).collect();
        assert!(matchers.contains(&&Matcher::Keyword { text: "_".into(), not_before_paren: true }));
        assert!(matchers.contains(&&Matcher::Keyword { text: "_1".into(), not_before_paren: false }));
    }
}
