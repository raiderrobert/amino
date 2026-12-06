//! Operator sets (SPEC.md §6.3–§6.5) and the precedence levels the expression grammar is derived from.

use crate::error::{Code, Error, Result};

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
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fixity {
    Prefix,
    InfixLeft,
    InfixRight,
}

/// The standard operator set: SPEC.md §6.3 as data, `(token, operator, fixity, binding power)`.
pub const STANDARD: [(Op, Fixity, u32); 12] = [
    (Op::Or, Fixity::InfixLeft, 10),
    (Op::And, Fixity::InfixLeft, 20),
    (Op::Not, Fixity::Prefix, 30),
    (Op::Eq, Fixity::InfixLeft, 40),
    (Op::Ne, Fixity::InfixLeft, 40),
    (Op::Lt, Fixity::InfixLeft, 40),
    (Op::Gt, Fixity::InfixLeft, 40),
    (Op::Le, Fixity::InfixLeft, 40),
    (Op::Ge, Fixity::InfixLeft, 40),
    (Op::In, Fixity::InfixLeft, 40),
    (Op::NotIn, Fixity::InfixLeft, 40),
    (Op::Contains, Fixity::InfixLeft, 40),
];

/// How a token is matched (SPEC.md §6.5): a symbol, a keyword followed by `!id_cont`, or `'not' S 'in' !id_cont`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Token {
    Symbol(&'static str),
    Keyword(&'static str),
    NotIn,
}

/// One level of the derived grammar: `level_k` of SPEC.md §6.5.
#[derive(Clone, Debug)]
pub struct Level {
    pub fixity: Fixity,
    pub binding_power: u32,
    pub tokens: Vec<(Token, Op)>,
}

/// Derives the grammar levels from an operator set, lowest binding power first, with each level's
/// tokens ordered as SPEC.md §6.5 requires: symbols longest first, then keywords, `not in` before `in`.
pub fn derive_levels(set: &[(Op, Fixity, u32)]) -> Vec<Level> {
    let mut bps: Vec<u32> = set.iter().map(|(_, _, bp)| *bp).collect();
    bps.sort_unstable();
    bps.dedup();
    bps.into_iter()
        .map(|bp| {
            let ops: Vec<&(Op, Fixity, u32)> = set.iter().filter(|(_, _, b)| *b == bp).collect();
            let fixity = ops[0].1;
            let mut tokens: Vec<(Token, Op)> = ops
                .iter()
                .map(|(op, _, _)| {
                    let t = op.token();
                    let tok = if *op == Op::NotIn {
                        Token::NotIn
                    } else if t.bytes().all(|b| b.is_ascii_alphabetic()) {
                        Token::Keyword(t)
                    } else {
                        Token::Symbol(t)
                    };
                    (tok, *op)
                })
                .collect();
            tokens.sort_by_key(|(tok, op)| match tok {
                Token::Symbol(s) => (0, usize::MAX - s.len(), *op as usize),
                Token::NotIn => (1, 0, 0),
                Token::Keyword(_) => (2, 0, *op as usize),
            });
            Level { fixity, binding_power: bp, tokens }
        })
        .collect()
}

/// Which built-in operators an engine enables (SPEC.md §6.4).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Preset(u16);

impl Preset {
    pub fn standard() -> Self {
        Preset(STANDARD.iter().fold(0, |m, (op, _, _)| m | op.bit()))
    }

    pub fn minimal() -> Self {
        Preset(Op::And.bit() | Op::Or.bit() | Op::Not.bit())
    }

    /// An explicit list of operator tokens, plus `and`, `or`, and `not`.
    pub fn list<S: AsRef<str>>(tokens: &[S]) -> Result<Self> {
        let mut p = Self::minimal();
        for t in tokens {
            let t = t.as_ref();
            match STANDARD.iter().find(|(op, _, _)| op.token() == t) {
                Some((op, _, _)) => p.0 |= op.bit(),
                None => return Err(Error::new(Code::Config, format!("{t:?} is not a built-in operator"))),
            }
        }
        Ok(p)
    }

    /// `standard`, `minimal`, or an error.
    pub fn named(name: &str) -> Result<Self> {
        match name {
            "standard" => Ok(Self::standard()),
            "minimal" => Ok(Self::minimal()),
            _ => Err(Error::new(Code::Config, format!("unknown operator preset {name:?}"))),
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
        let levels = derive_levels(&STANDARD);
        let shape: Vec<(Fixity, Vec<&str>)> =
            levels.iter().map(|l| (l.fixity, l.tokens.iter().map(|(_, op)| op.token()).collect())).collect();
        assert_eq!(
            shape,
            vec![
                (Fixity::InfixLeft, vec!["or"]),
                (Fixity::InfixLeft, vec!["and"]),
                (Fixity::Prefix, vec!["not"]),
                (Fixity::InfixLeft, vec!["!=", "<=", ">=", "=", "<", ">", "not in", "in", "contains"]),
            ]
        );
    }
}
