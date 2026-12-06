//! A recursive-descent parser for `spec/grammar/rules.peg`, generalised to the derived grammars of SPEC.md §6.5.
//!
//! `level` implements `level_k` for each precedence level, so for the standard operator set it implements
//! `or_expr`, `and_expr`, `not_expr`, and `cmp_expr`; `operand`, `group`, `call`, `arguments`, and `field` are
//! the rules of the same names. Nesting depth (SPEC.md §6.6) is tracked as the parse goes: the parse aborts with
//! `depth_exceeded` when it consumes a token deeper than the maximum, which for this grammar is the
//! viable-prefix rule of SPEC.md §7.7 step 2.

use crate::error::{Code, Error, Result};
use crate::expr::ops::{Fixity, Level, Op, Token};
use crate::lex::{Cursor, Fail, PResult, is_id_cont};
use crate::literal::Lit;

/// A node of the parse tree, with its byte span in the expression text.
#[derive(Clone, Debug, PartialEq)]
pub struct Node {
    pub kind: Kind,
    pub start: usize,
    pub end: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    Lit(Lit),
    Field(Vec<String>),
    Call(String, Vec<Node>),
    Prefix(Op, Box<Node>),
    Infix(Op, Box<Node>, Box<Node>),
}

/// Parses expression text with the given grammar levels. Checks the length limit first (SPEC.md §7.7 step 1),
/// then depth and syntax (step 2), then literal ranges, which SPEC.md §4.4 reports as `syntax`.
pub fn parse_expression(text: &str, levels: &[Level], max_length: usize, max_depth: usize) -> Result<Node> {
    if text.len() > max_length {
        return Err(Error::new(
            Code::LengthExceeded,
            format!("expression is {} octets long; the maximum is {max_length}", text.len()),
        ));
    }
    let mut p = Parser { c: Cursor::new(text, max_depth), levels };
    p.c.ws();
    let result = p.level(0);
    match result {
        Ok(node) => {
            p.c.ws();
            if !p.c.at_end() {
                p.c.miss();
                let (at, msg) = p.c.unexpected();
                return Err(Error::at(Code::Syntax, at, msg));
            }
            if let Some((at, msg)) = p.c.first_range_error() {
                return Err(Error::at(Code::Syntax, *at, msg.clone()));
            }
            Ok(node)
        }
        Err(Fail::NoMatch) => {
            let (at, msg) = p.c.unexpected();
            Err(Error::at(Code::Syntax, at, msg))
        }
        Err(Fail::Depth(at)) => Err(Error::at(Code::DepthExceeded, at, format!("nesting is deeper than {max_depth}"))),
    }
}

/// Whether text matches the grammar's start rule, ignoring limits and literal ranges. For tests against the PEG files.
pub fn matches_grammar(text: &str, levels: &[Level]) -> bool {
    let mut p = Parser { c: Cursor::new(text, usize::MAX), levels };
    p.c.ws();
    match p.level(0) {
        Ok(_) => {
            p.c.ws();
            p.c.at_end()
        }
        Err(_) => false,
    }
}

struct Parser<'a> {
    c: Cursor<'a>,
    levels: &'a [Level],
}

impl<'a> Parser<'a> {
    /// `level_k` of SPEC.md §6.5. `k == levels.len()` is `level_n1 <- operand`.
    fn level(&mut self, k: usize) -> PResult<Node> {
        let Some(level) = self.levels.get(k) else { return self.operand() };
        match level.fixity {
            Fixity::Prefix => {
                let start = self.c.pos;
                self.c.depth += 1;
                let attempt = self.prefix_application(k);
                self.c.depth -= 1;
                match attempt {
                    Ok(Some((op, inner))) => {
                        let end = inner.end;
                        Ok(Node { kind: Kind::Prefix(op, Box::new(inner)), start, end })
                    }
                    Ok(None) | Err(Fail::NoMatch) => {
                        self.c.restore(start);
                        self.level(k + 1)
                    }
                    Err(e) => Err(e),
                }
            }
            Fixity::InfixLeft => {
                let mut left = self.level(k + 1)?;
                loop {
                    let save = self.c.pos;
                    self.c.ws();
                    let Some(op) = self.op_token(k)? else {
                        self.c.restore(save);
                        break;
                    };
                    self.c.ws();
                    match self.level(k + 1) {
                        Ok(right) => {
                            let (start, end) = (left.start, right.end);
                            left = Node { kind: Kind::Infix(op, Box::new(left), Box::new(right)), start, end };
                        }
                        Err(Fail::NoMatch) => {
                            self.c.restore(save);
                            break;
                        }
                        Err(e) => return Err(e),
                    }
                }
                Ok(left)
            }
            Fixity::InfixRight => {
                let left = self.level(k + 1)?;
                let save = self.c.pos;
                self.c.ws();
                let Some(op) = self.op_token(k)? else {
                    self.c.restore(save);
                    return Ok(left);
                };
                self.c.ws();
                match self.level(k) {
                    Ok(right) => {
                        let (start, end) = (left.start, right.end);
                        Ok(Node { kind: Kind::Infix(op, Box::new(left), Box::new(right)), start, end })
                    }
                    Err(Fail::NoMatch) => {
                        self.c.restore(save);
                        Ok(left)
                    }
                    Err(e) => Err(e),
                }
            }
        }
    }

    /// `pre_k s level_k`, the first alternative of a prefix level.
    fn prefix_application(&mut self, k: usize) -> PResult<Option<(Op, Node)>> {
        let Some(op) = self.op_token(k)? else { return Ok(None) };
        self.c.ws();
        let inner = self.level(k)?;
        Ok(Some((op, inner)))
    }

    /// `op_k` or `pre_k`: the first token of level `k` that matches here.
    fn op_token(&mut self, k: usize) -> PResult<Option<Op>> {
        for (tok, op) in &self.levels[k].tokens {
            let matched = match tok {
                Token::Symbol(s) => self.c.eat_str(s)?,
                Token::Keyword(w) => self.c.keyword(w)?,
                Token::NotIn => self.not_in()?,
            };
            if matched {
                return Ok(Some(*op));
            }
        }
        Ok(None)
    }

    /// `NOT_IN <- 'not' S 'in' !id_cont`.
    fn not_in(&mut self) -> PResult<bool> {
        let start = self.c.pos;
        let b = self.c.b;
        if !b[start..].starts_with(b"not") {
            self.c.miss();
            return Ok(false);
        }
        let mut p = start + 3;
        let ws_start = p;
        while matches!(b.get(p), Some(b' ' | b'\t')) {
            p += 1;
        }
        if p == ws_start || !b[p..].starts_with(b"in") || b.get(p + 2).is_some_and(|&c| is_id_cont(c)) {
            self.c.miss();
            return Ok(false);
        }
        self.c.guard()?;
        self.c.pos = p + 2;
        Ok(true)
    }

    /// `operand <- group / literal / call / field`.
    fn operand(&mut self) -> PResult<Node> {
        let start = self.c.pos;
        match self.c.peek() {
            Some(b'(') => self.group(),
            Some(b'-' | b'0'..=b'9' | b'\'' | b'[') => self.literal(start),
            Some(b't' | b'f') if self.c.sees_keyword("true") || self.c.sees_keyword("false") => self.literal(start),
            Some(_) => {
                let Some(name) = self.c.identifier()? else { return Err(Fail::NoMatch) };
                if self.c.peek() == Some(b'(') {
                    let after_name = self.c.pos;
                    match self.call_rest(name, start) {
                        Ok(node) => return Ok(node),
                        Err(Fail::NoMatch) => self.c.restore(after_name),
                        Err(e) => return Err(e),
                    }
                }
                self.field_rest(name, start)
            }
            None => {
                self.c.miss();
                Err(Fail::NoMatch)
            }
        }
    }

    fn literal(&mut self, start: usize) -> PResult<Node> {
        match self.c.element()? {
            Some(lit) => Ok(Node { kind: Kind::Lit(lit), start, end: self.c.pos }),
            None => {
                self.c.restore(start);
                Err(Fail::NoMatch)
            }
        }
    }

    /// `group <- '(' s or_expr s ')'`. A group is one level of nesting.
    fn group(&mut self) -> PResult<Node> {
        let start = self.c.pos;
        self.c.depth += 1;
        let r = self.group_body();
        self.c.depth -= 1;
        if matches!(r, Err(Fail::NoMatch)) {
            self.c.restore(start);
        }
        r
    }

    fn group_body(&mut self) -> PResult<Node> {
        if !self.c.eat(b'(')? {
            return Err(Fail::NoMatch);
        }
        self.c.ws();
        let inner = self.level(0)?;
        self.c.ws();
        if !self.c.eat(b')')? {
            return Err(Fail::NoMatch);
        }
        Ok(inner)
    }

    /// The rest of `call <- identifier '(' s arguments? s ')'` after the identifier. The argument list is one level of nesting.
    fn call_rest(&mut self, name: &'a str, start: usize) -> PResult<Node> {
        if !self.c.eat(b'(')? {
            return Err(Fail::NoMatch);
        }
        self.c.ws();
        let mut args = Vec::new();
        let before_args = self.c.pos;
        self.c.depth += 1;
        let r = self.arguments(&mut args);
        self.c.depth -= 1;
        match r {
            Ok(()) => {}
            Err(Fail::NoMatch) => {
                args.clear();
                self.c.restore(before_args);
            }
            Err(e) => return Err(e),
        }
        self.c.ws();
        if !self.c.eat(b')')? {
            return Err(Fail::NoMatch);
        }
        Ok(Node { kind: Kind::Call(name.to_owned(), args), start, end: self.c.pos })
    }

    /// `arguments <- or_expr (s ',' s or_expr)*`.
    fn arguments(&mut self, args: &mut Vec<Node>) -> PResult<()> {
        args.push(self.level(0)?);
        loop {
            let save = self.c.pos;
            self.c.ws();
            if !self.c.eat(b',')? {
                self.c.restore(save);
                return Ok(());
            }
            self.c.ws();
            match self.level(0) {
                Ok(a) => args.push(a),
                Err(Fail::NoMatch) => {
                    self.c.restore(save);
                    return Ok(());
                }
                Err(e) => return Err(e),
            }
        }
    }

    /// The rest of `field <- identifier ('.' identifier)*` after the first identifier.
    fn field_rest(&mut self, first: &'a str, start: usize) -> PResult<Node> {
        let mut path = vec![first.to_owned()];
        loop {
            let save = self.c.pos;
            if !self.c.eat(b'.')? {
                break;
            }
            match self.c.identifier()? {
                Some(seg) => path.push(seg.to_owned()),
                None => {
                    self.c.restore(save);
                    break;
                }
            }
        }
        Ok(Node { kind: Kind::Field(path), start, end: self.c.pos })
    }
}
