//! A recursive-descent parser for `spec/grammar/rules.peg`, generalised to the derived grammars of SPEC.md §6.5.
//!
//! `level` implements `level_k` for each precedence level, so for the standard operator set it implements
//! `or_expr`, `and_expr`, `not_expr`, and `cmp_expr` (with `presence`); `operand`, `group`, `call`, `arguments`, and
//! `field` are the rules of the same names. Nesting depth (SPEC.md §6.6) is tracked as the parse goes: the parse
//! stops with `depth_exceeded` when it reads text, a token or whitespace, deeper than the maximum, which is the
//! decision of SPEC.md §7.7 step 3, since every prefix of a well-formed text can be completed.
//!
//! The applications of one left- or right-associative level are kept in one [`Kind::Chain`] node, read with a
//! loop, so that the parser, the checker, and the evaluator recurse only as deep as the text nests, never as long
//! as a chain such as `a or b or c or …` runs.

use crate::error::{Code, Error, Result};
use crate::expr::ops::{Fixity, Level, Matcher, OperatorSet};
use crate::lex::{Cursor, Fail, PResult, is_id_cont};
use crate::literal::Lit;

/// A node of the parse tree, with its byte span in the expression text.
#[derive(Clone, Debug, PartialEq)]
pub struct Node {
    pub kind: Kind,
    pub start: usize,
    pub end: usize,
    /// Whether the node was written in parentheses.
    pub grouped: bool,
}

impl Drop for Node {
    /// Drops the tree with a loop, so that dropping never recurses as deep as the tree.
    fn drop(&mut self) {
        let mut pending: Vec<Node> = Vec::new();
        take_children(&mut self.kind, &mut pending);
        while let Some(mut n) = pending.pop() {
            take_children(&mut n.kind, &mut pending);
        }
    }
}

fn take_children(kind: &mut Kind, out: &mut Vec<Node>) {
    match kind {
        Kind::Lit(_) | Kind::Field(_) => {}
        Kind::Call(_, args) => out.append(args),
        Kind::Chain { operands, .. } => out.append(operands),
        Kind::Prefix(_, x) | Kind::Presence { operand: x, .. } => out.push(std::mem::replace(&mut **x, leaf())),
        Kind::Infix(_, l, r) => {
            out.push(std::mem::replace(&mut **l, leaf()));
            out.push(std::mem::replace(&mut **r, leaf()));
        }
    }
}

fn leaf() -> Node {
    Node { kind: Kind::Field(Vec::new()), start: 0, end: 0, grouped: false }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    Lit(Lit),
    Field(Vec<String>),
    Call(String, Vec<Node>),
    /// A prefix operator application: the index of its token entry, and the operand.
    Prefix(usize, Box<Node>),
    /// One application of a non-associative infix operator: the index of its token entry, and the operands.
    Infix(usize, Box<Node>, Box<Node>),
    /// The applications of one left- or right-associative level: `operands[0] tokens[0] operands[1] …`, grouped
    /// from the left when `right` is false and from the right when it is true. Never fewer than two operands.
    Chain {
        tokens: Vec<usize>,
        operands: Vec<Node>,
        right: bool,
    },
    /// `is missing`, or `is not missing` when `negated`.
    Presence {
        negated: bool,
        operand: Box<Node>,
    },
}

/// Parses expression text with an operator set. Checks the length limit first (SPEC.md §7.7 step 2), then depth
/// and syntax (step 3), then literal ranges (step 4).
pub fn parse_expression(text: &str, ops: &OperatorSet, max_length: usize, max_depth: usize) -> Result<Node> {
    if text.len() > max_length {
        return Err(Error::new(
            Code::LengthExceeded,
            format!("expression is {} octets long; the maximum is {max_length}", text.len()),
        ));
    }
    let mut p = Parser { c: Cursor::new(text, max_depth), ops };
    match p.expression() {
        Ok(Some(node)) => {
            if let Some((at, msg)) = p.c.first_range_error() {
                return Err(Error::at(Code::Syntax, *at, msg.clone()));
            }
            Ok(node)
        }
        Ok(None) | Err(Fail::NoMatch) => {
            let (at, msg) = p.c.unexpected();
            Err(Error::at(Code::Syntax, at, msg))
        }
        Err(Fail::Depth(at)) => Err(Error::at(Code::DepthExceeded, at, format!("nesting is deeper than {max_depth}"))),
    }
}

/// The parse tree of a well-formed text, ignoring literal ranges, with nesting bounded by `max_depth`. For tests
/// that compare the parser with the PEG files; not part of the API.
#[cfg(feature = "testing")]
pub fn parse_for_tests(text: &str, ops: &OperatorSet, max_depth: usize) -> Option<Node> {
    Parser { c: Cursor::new(text, max_depth), ops }.expression().ok().flatten()
}

struct Parser<'a> {
    c: Cursor<'a>,
    ops: &'a OperatorSet,
}

fn node(kind: Kind, start: usize, end: usize) -> Node {
    Node { kind, start, end, grouped: false }
}

impl<'a> Parser<'a> {
    fn levels(&self) -> &'a [Level] {
        &self.ops.levels
    }

    /// `expression <- s level_1 s eof`.
    fn expression(&mut self) -> PResult<Option<Node>> {
        self.c.ws()?;
        let n = self.level(0)?;
        self.c.ws()?;
        if !self.c.at_end() {
            self.c.miss();
            return Ok(None);
        }
        Ok(Some(n))
    }

    /// `level_k` of SPEC.md §6.5. `k == levels.len()` is `level_n1 <- operand`. Each form of level is its own
    /// function, so that the frames of this recursion, one per level for each nesting, stay small.
    #[inline(always)]
    fn level(&mut self, k: usize) -> PResult<Node> {
        let Some(level) = self.levels().get(k) else { return self.operand() };
        match level.fixity {
            Fixity::Prefix => self.prefix_level(k),
            Fixity::InfixLeft => self.chain_level(k, false),
            Fixity::InfixRight => self.chain_level(k, true),
            Fixity::InfixNone => self.none_level(k, level.presence),
        }
    }

    /// `level_k <- pre_k s level_k / level_k1`.
    #[inline(never)]
    fn prefix_level(&mut self, k: usize) -> PResult<Node> {
        let start = self.c.pos;
        match self.prefix_application(k) {
            Ok(Some((tok, inner))) => {
                let end = inner.end;
                Ok(node(Kind::Prefix(tok, Box::new(inner)), start, end))
            }
            Ok(None) | Err(Fail::NoMatch) => {
                self.c.restore(start);
                self.level(k + 1)
            }
            Err(e) => Err(e),
        }
    }

    /// `level_k <- level_k1 (s op_k s level_k1)*` for a left-associative level, and
    /// `level_k <- level_k1 (s op_k s level_k)?` for a right-associative one. Both recognise the same texts as the
    /// loop, which differ only in how the applications group; [`Kind::Chain`] records which.
    #[inline(never)]
    fn chain_level(&mut self, k: usize, right: bool) -> PResult<Node> {
        let first = self.level(k + 1)?;
        let Some((tok, second)) = self.infix_tail(k)? else { return Ok(first) };
        let start = first.start;
        let mut tokens = vec![tok];
        let mut operands = vec![first, second];
        while let Some((tok, next)) = self.infix_tail(k)? {
            tokens.push(tok);
            operands.push(next);
        }
        let end = operands.last().map_or(start, |n| n.end);
        Ok(node(Kind::Chain { tokens, operands, right }, start, end))
    }

    /// `level_k <- level_k1 (s op_k s level_k1)?`, with `/ s presence` at binding power 40.
    #[inline(never)]
    fn none_level(&mut self, k: usize, presence: bool) -> PResult<Node> {
        let left = self.level(k + 1)?;
        if let Some((tok, right)) = self.infix_tail(k)? {
            let (start, end) = (left.start, right.end);
            return Ok(node(Kind::Infix(tok, Box::new(left), Box::new(right)), start, end));
        }
        if presence && let Some((negated, end)) = self.presence()? {
            let start = left.start;
            return Ok(node(Kind::Presence { negated, operand: Box::new(left) }, start, end));
        }
        Ok(left)
    }

    /// `s op_k s level_k1`, restoring the position when it does not match.
    #[inline(never)]
    fn infix_tail(&mut self, k: usize) -> PResult<Option<(usize, Node)>> {
        let save = self.c.pos;
        self.c.ws()?;
        let Some(tok) = self.op_token(k)? else {
            self.c.restore(save);
            return Ok(None);
        };
        self.c.ws()?;
        match self.level(k + 1) {
            Ok(right) => Ok(Some((tok, right))),
            Err(Fail::NoMatch) => {
                self.c.restore(save);
                Ok(None)
            }
            Err(e) => Err(e),
        }
    }

    /// `s presence`, with `presence <- IS S (NOT S)? MISSING`. Returns whether it is negated, and its end.
    #[inline(never)]
    fn presence(&mut self) -> PResult<Option<(bool, usize)>> {
        let save = self.c.pos;
        self.c.ws()?;
        if !self.c.keyword("is")? || !self.c.ws1()? {
            self.c.restore(save);
            return Ok(None);
        }
        let before_not = self.c.pos;
        let negated = self.c.keyword("not")? && self.c.ws1()?;
        if !negated {
            self.c.restore(before_not);
        }
        if !self.c.keyword("missing")? {
            self.c.restore(save);
            return Ok(None);
        }
        Ok(Some((negated, self.c.pos)))
    }

    /// `pre_k s level_k`, the first alternative of a prefix level. The application covers its operand.
    #[inline(never)]
    fn prefix_application(&mut self, k: usize) -> PResult<Option<(usize, Node)>> {
        let Some(tok) = self.op_token(k)? else { return Ok(None) };
        self.c.depth += 1;
        let inner = crate::stack::guard(|| self.prefix_operand(k));
        self.c.depth -= 1;
        Ok(Some((tok, inner?)))
    }

    #[inline(always)]
    fn prefix_operand(&mut self, k: usize) -> PResult<Node> {
        self.c.ws()?;
        self.level(k)
    }

    /// `op_k` or `pre_k`: the first token of level `k` that matches here.
    #[inline(never)]
    fn op_token(&mut self, k: usize) -> PResult<Option<usize>> {
        for (matcher, tok) in &self.levels()[k].tokens {
            let matched = match matcher {
                Matcher::Symbol { text, refuse } => {
                    let after = self.c.pos + text.len();
                    let rest = self.c.b.get(after..).unwrap_or_default();
                    if refuse.iter().any(|r| rest.starts_with(r.as_bytes())) {
                        self.c.miss();
                        false
                    } else {
                        self.c.eat_str(text)?
                    }
                }
                Matcher::Keyword { text, not_before_paren } => {
                    if *not_before_paren && self.c.b.get(self.c.pos + text.len()) == Some(&b'(') {
                        self.c.miss();
                        false
                    } else {
                        self.c.keyword(text)?
                    }
                }
                Matcher::NotIn => self.not_in()?,
            };
            if matched {
                return Ok(Some(*tok));
            }
        }
        Ok(None)
    }

    /// `NOT_IN <- 'not' S 'in' !id_cont`.
    #[inline(never)]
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
    #[inline(never)]
    fn operand(&mut self) -> PResult<Node> {
        crate::stack::guard(|| self.operand_inner())
    }

    fn operand_inner(&mut self) -> PResult<Node> {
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
                        Ok(n) => return Ok(n),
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

    #[inline(never)]
    fn literal(&mut self, start: usize) -> PResult<Node> {
        match self.c.element()? {
            Some(lit) => Ok(node(Kind::Lit(lit), start, self.c.pos)),
            None => {
                self.c.restore(start);
                Err(Fail::NoMatch)
            }
        }
    }

    /// `group <- '(' s or_expr s ')'`. A group covers the text between its parentheses (SPEC.md §6.6).
    fn group(&mut self) -> PResult<Node> {
        let start = self.c.pos;
        let r = self.group_body();
        if matches!(r, Err(Fail::NoMatch)) {
            self.c.restore(start);
        }
        r
    }

    #[inline(never)]
    fn group_body(&mut self) -> PResult<Node> {
        if !self.c.eat(b'(')? {
            return Err(Fail::NoMatch);
        }
        self.c.depth += 1;
        let inner = self.group_inner();
        self.c.depth -= 1;
        let mut inner = inner?;
        if !self.c.eat(b')')? {
            return Err(Fail::NoMatch);
        }
        inner.grouped = true;
        Ok(inner)
    }

    #[inline(always)]
    fn group_inner(&mut self) -> PResult<Node> {
        self.c.ws()?;
        let inner = self.level(0)?;
        self.c.ws()?;
        Ok(inner)
    }

    /// The rest of `call <- identifier '(' s arguments? s ')'` after the identifier. The argument list covers the
    /// text between the parentheses, so `f()` adds no depth and `f( )` adds one level.
    #[inline(never)]
    fn call_rest(&mut self, name: &'a str, start: usize) -> PResult<Node> {
        if !self.c.eat(b'(')? {
            return Err(Fail::NoMatch);
        }
        self.c.depth += 1;
        let r = self.call_inner();
        self.c.depth -= 1;
        let args = r?;
        if !self.c.eat(b')')? {
            return Err(Fail::NoMatch);
        }
        Ok(node(Kind::Call(name.to_owned(), args), start, self.c.pos))
    }

    #[inline(never)]
    fn call_inner(&mut self) -> PResult<Vec<Node>> {
        self.c.ws()?;
        let mut args = Vec::new();
        let before_args = self.c.pos;
        match self.arguments(&mut args) {
            Ok(()) => {}
            Err(Fail::NoMatch) => {
                args.clear();
                self.c.restore(before_args);
            }
            Err(e) => return Err(e),
        }
        self.c.ws()?;
        Ok(args)
    }

    /// `arguments <- or_expr (s ',' s or_expr)*`.
    #[inline(never)]
    fn arguments(&mut self, args: &mut Vec<Node>) -> PResult<()> {
        args.push(self.level(0)?);
        loop {
            let save = self.c.pos;
            self.c.ws()?;
            if !self.c.eat(b',')? {
                self.c.restore(save);
                return Ok(());
            }
            self.c.ws()?;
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
    #[inline(never)]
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
        Ok(node(Kind::Field(path), start, self.c.pos))
    }
}
