//! Lexical rules shared by `schema.peg` and `rules.peg` (SPEC.md §4), as a byte cursor.
//!
//! Every rule that the two grammars share is implemented once here: `element`, `list`,
//! `float`, `integer`, `string`, `boolean`, `identifier`, `name`, `reserved`, `s`, and `S`.

use crate::literal::Lit;

/// Why a rule did not match. `NoMatch` is ordinary PEG failure; `Depth` aborts the parse (SPEC.md §7.7 step 2).
#[derive(Debug)]
pub(crate) enum Fail {
    NoMatch,
    Depth(usize),
}

pub(crate) type PResult<T> = Result<T, Fail>;

/// The keywords of SPEC.md §4.3, reserved in every letter case.
pub const KEYWORDS: [&str; 7] = ["and", "contains", "false", "in", "not", "or", "true"];

pub(crate) struct Cursor<'a> {
    pub src: &'a str,
    pub b: &'a [u8],
    pub pos: usize,
    pub furthest: usize,
    pub depth: usize,
    pub max_depth: usize,
    pub range_errors: Vec<(usize, String)>,
    ws_cache: (usize, usize),
}

#[inline]
pub(crate) fn is_name_start(b: u8) -> bool {
    b.is_ascii_alphabetic() || b == b'_'
}

#[inline]
pub(crate) fn is_id_cont(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

/// True when `s` is a reserved word (SPEC.md §4.3): a keyword in any letter case, `struct`, or `List`.
pub fn is_reserved(s: &str) -> bool {
    s == "struct" || s == "List" || KEYWORDS.iter().any(|k| k.eq_ignore_ascii_case(s))
}

/// True when `s` matches the `name` rule.
pub fn is_name(s: &str) -> bool {
    let b = s.as_bytes();
    !b.is_empty() && is_name_start(b[0]) && b[1..].iter().all(|&c| is_id_cont(c))
}

/// The smallest decimal magnitude that rounds to infinity in binary64 with ties to even: 2^1024 - 2^970.
const FLOAT_OVERFLOW: &str = "179769313486231580793728971405303415079934132710037826936173778980444968292764750946649017977587207096330286416692887910946555547851940402630657488671505820681908902000708383676273854845817711531764475730270069855571366959622842914819860834936475292719074168444365510704342711559699508093042880177904174497792";

/// Whether a `float` literal rounds to a finite binary64 value (SPEC.md §4.4), decided on its digits alone.
pub fn float_is_finite(text: &str) -> bool {
    let digits = text.trim_start_matches('-');
    let int = digits.split('.').next().unwrap_or("").trim_start_matches('0');
    match int.len().cmp(&FLOAT_OVERFLOW.len()) {
        std::cmp::Ordering::Less => true,
        std::cmp::Ordering::Greater => false,
        std::cmp::Ordering::Equal => int < FLOAT_OVERFLOW,
    }
}

/// The value of a `float` literal, or `None` when it does not round to a finite value. Correctly rounded, and
/// `-0.0` is positive zero (SPEC.md §4.4).
#[cfg(feature = "eval")]
fn float_value(text: &str) -> Option<f64> {
    text.parse::<f64>().ok().filter(|v| v.is_finite()).map(crate::value::positive_zero)
}

/// The value of a `float` literal, or `None` when it does not round to a finite value. The validator-only build
/// never uses float values, so this one is approximate and skips the correctly rounded parser and its tables.
#[cfg(not(feature = "eval"))]
fn float_value(text: &str) -> Option<f64> {
    if !float_is_finite(text) {
        return None;
    }
    let (negative, digits) = match text.strip_prefix('-') {
        Some(d) => (true, d),
        None => (false, text),
    };
    let (int, frac) = digits.split_once('.').unwrap_or((digits, ""));
    let mut v = 0.0f64;
    for d in int.bytes() {
        v = v * 10.0 + f64::from(d - b'0');
    }
    let mut scale = 1.0f64;
    for d in frac.bytes() {
        scale /= 10.0;
        v += f64::from(d - b'0') * scale;
    }
    Some(crate::value::positive_zero(if negative { -v } else { v }))
}

impl<'a> Cursor<'a> {
    pub fn new(src: &'a str, max_depth: usize) -> Self {
        Cursor {
            src,
            b: src.as_bytes(),
            pos: 0,
            furthest: 0,
            depth: 0,
            max_depth,
            range_errors: Vec::new(),
            ws_cache: (usize::MAX, 0),
        }
    }

    #[inline]
    pub fn peek(&self) -> Option<u8> {
        self.b.get(self.pos).copied()
    }

    #[inline]
    pub fn peek_at(&self, k: usize) -> Option<u8> {
        self.b.get(self.pos + k).copied()
    }

    #[inline]
    pub fn at_end(&self) -> bool {
        self.pos >= self.b.len()
    }

    /// Backtracks to `save`, dropping literal range errors found after it.
    #[inline]
    pub fn restore(&mut self, save: usize) {
        self.pos = save;
        while self.range_errors.last().is_some_and(|(o, _)| *o >= save) {
            self.range_errors.pop();
        }
    }

    #[inline]
    pub fn miss(&mut self) {
        if self.pos > self.furthest {
            self.furthest = self.pos;
        }
    }

    /// Called when a terminal is about to be consumed: a terminal deeper than the maximum depth aborts the parse.
    #[inline]
    pub fn guard(&self) -> PResult<()> {
        if self.depth > self.max_depth { Err(Fail::Depth(self.pos)) } else { Ok(()) }
    }

    /// Consumes the byte `c` if it is next.
    #[inline]
    pub fn eat(&mut self, c: u8) -> PResult<bool> {
        if self.peek() == Some(c) {
            self.guard()?;
            self.pos += 1;
            Ok(true)
        } else {
            self.miss();
            Ok(false)
        }
    }

    /// Consumes the literal text `t` if it is next.
    #[inline]
    pub fn eat_str(&mut self, t: &str) -> PResult<bool> {
        if self.b[self.pos..].starts_with(t.as_bytes()) {
            self.guard()?;
            self.pos += t.len();
            Ok(true)
        } else {
            self.miss();
            Ok(false)
        }
    }

    /// Rule `s`: `[ \t]*`. Remembers the last run it skipped, because every precedence level tries `s` before an
    /// operator at the same position. Whitespace is text too: inside more open constructs than the maximum depth,
    /// it ends the parse with `depth_exceeded` (SPEC.md §6.6), so `f( )` adds a level where `f()` does not.
    #[inline]
    pub fn ws(&mut self) -> PResult<()> {
        let start = self.pos;
        if start == self.ws_cache.0 {
            self.pos = self.ws_cache.1;
        } else {
            self.pos += self.b[start..].iter().take_while(|&&c| c == b' ' || c == b'\t').count();
            self.ws_cache = (start, self.pos);
        }
        if self.pos > start && self.depth > self.max_depth {
            return Err(Fail::Depth(start));
        }
        Ok(())
    }

    /// Rule `S`: `[ \t]+`.
    #[inline]
    pub fn ws1(&mut self) -> PResult<bool> {
        let start = self.pos;
        self.ws()?;
        if self.pos == start {
            self.miss();
            Ok(false)
        } else {
            Ok(true)
        }
    }

    /// The end of the longest `name` starting at `at`, or `at` when none starts there.
    #[inline]
    pub fn name_end(&self, at: usize) -> usize {
        match self.b.get(at) {
            Some(&c) if is_name_start(c) => {
                let mut e = at + 1;
                while e < self.b.len() && is_id_cont(self.b[e]) {
                    e += 1;
                }
                e
            }
            _ => at,
        }
    }

    /// `'kw' !id_cont`, for a keyword made of name characters.
    #[inline]
    pub fn keyword(&mut self, kw: &str) -> PResult<bool> {
        let end = self.pos + kw.len();
        if self.b[self.pos..].starts_with(kw.as_bytes()) && !self.b.get(end).is_some_and(|&c| is_id_cont(c)) {
            self.guard()?;
            self.pos = end;
            Ok(true)
        } else {
            self.miss();
            Ok(false)
        }
    }

    /// True when `'kw' !id_cont` would match here, without consuming it.
    #[inline]
    pub fn sees_keyword(&self, kw: &str) -> bool {
        let end = self.pos + kw.len();
        self.b[self.pos..].starts_with(kw.as_bytes()) && !self.b.get(end).is_some_and(|&c| is_id_cont(c))
    }

    /// Rule `identifier`: `!reserved name`. Returns the identifier's text.
    #[inline]
    pub fn identifier(&mut self) -> PResult<Option<&'a str>> {
        let end = self.name_end(self.pos);
        if end == self.pos {
            self.miss();
            return Ok(None);
        }
        let text = &self.src[self.pos..end];
        if is_reserved(text) {
            self.miss();
            return Ok(None);
        }
        self.guard()?;
        self.pos = end;
        Ok(Some(text))
    }

    /// Rule `element` (and `literal`, which has the same alternatives): `float / integer / string / boolean / list`.
    pub fn element(&mut self) -> PResult<Option<Lit>> {
        match self.peek() {
            Some(b'-' | b'0'..=b'9') => self.number(),
            Some(b'\'') => self.string(),
            Some(b'[') => self.list(),
            Some(b't') => Ok(if self.keyword("true")? { Some(Lit::Bool(true)) } else { None }),
            Some(b'f') => Ok(if self.keyword("false")? { Some(Lit::Bool(false)) } else { None }),
            _ => {
                self.miss();
                Ok(None)
            }
        }
    }

    /// `float / integer`, where `float <- '-'? digit+ '.' digit+ !id_cont` and `integer <- '-'? digit+ !id_cont`.
    fn number(&mut self) -> PResult<Option<Lit>> {
        let start = self.pos;
        let mut p = start;
        if self.b.get(p) == Some(&b'-') {
            p += 1;
        }
        let digits = p;
        while self.b.get(p).is_some_and(u8::is_ascii_digit) {
            p += 1;
        }
        if p == digits {
            self.pos = p;
            self.miss();
            self.pos = start;
            return Ok(None);
        }
        let int_end = p;
        let mut end = int_end;
        let mut float = false;
        if self.b.get(p) == Some(&b'.') && self.b.get(p + 1).is_some_and(u8::is_ascii_digit) {
            p += 1;
            while self.b.get(p).is_some_and(u8::is_ascii_digit) {
                p += 1;
            }
            if !self.b.get(p).is_some_and(|&c| is_id_cont(c)) {
                float = true;
                end = p;
            }
        }
        if !float && self.b.get(int_end).is_some_and(|&c| is_id_cont(c)) {
            self.pos = int_end;
            self.miss();
            self.pos = start;
            return Ok(None);
        }
        self.guard()?;
        let text = &self.src[start..end];
        self.pos = end;
        if float {
            match float_value(text) {
                Some(v) => Ok(Some(Lit::Float(v))),
                None => {
                    self.range_errors.push((start, format!("float literal {text} does not round to a finite value")));
                    Ok(Some(Lit::Float(0.0)))
                }
            }
        } else {
            match text.parse::<i64>() {
                Ok(v) => Ok(Some(Lit::Int(v))),
                Err(_) => {
                    self.range_errors.push((start, format!("integer literal {text} is outside the Int range")));
                    Ok(Some(Lit::Int(0)))
                }
            }
        }
    }

    /// `string <- "'" str_char* "'"` with `str_char <- !"'" [\t\u0020-\u007E\u00A0-\U0010FFFF]`. In UTF-8 the
    /// excluded C1 controls U+0080 to U+009F are the byte 0xC2 followed by 0x80 to 0x9F.
    fn string(&mut self) -> PResult<Option<Lit>> {
        let start = self.pos;
        let mut p = start + 1;
        loop {
            match self.b.get(p) {
                Some(b'\'') => break,
                Some(0xC2) if self.b.get(p + 1).is_some_and(|c| (0x80..=0x9F).contains(c)) => {
                    self.pos = p;
                    self.miss();
                    self.pos = start;
                    return Ok(None);
                }
                Some(&c) if c == b'\t' || (0x20..0x7F).contains(&c) || c >= 0x80 => p += 1,
                _ => {
                    self.pos = p;
                    self.miss();
                    self.pos = start;
                    return Ok(None);
                }
            }
        }
        self.guard()?;
        self.pos = p + 1;
        Ok(Some(Lit::Str(self.src[start + 1..p].to_owned())))
    }

    /// `list <- '[' s (element (s ',' s element)*)? s ']'`. A list literal covers the text between its brackets,
    /// one level of nesting (SPEC.md §6.6).
    fn list(&mut self) -> PResult<Option<Lit>> {
        let start = self.pos;
        if !self.eat(b'[')? {
            return Ok(None);
        }
        self.depth += 1;
        let r = crate::stack::guard(|| self.list_body());
        self.depth -= 1;
        match r {
            Ok(Some(items)) if self.eat(b']')? => Ok(Some(Lit::List(items))),
            Ok(_) => {
                self.restore(start);
                Ok(None)
            }
            Err(e) => Err(e),
        }
    }

    fn list_body(&mut self) -> PResult<Option<Vec<Lit>>> {
        self.ws()?;
        let mut items = Vec::new();
        if let Some(first) = self.element()? {
            items.push(first);
            loop {
                let save = self.pos;
                self.ws()?;
                if !self.eat(b',')? {
                    self.restore(save);
                    break;
                }
                self.ws()?;
                match self.element()? {
                    Some(e) => items.push(e),
                    None => {
                        self.restore(save);
                        break;
                    }
                }
            }
        }
        self.ws()?;
        Ok(Some(items))
    }

    /// The first literal range error, if the parse kept any.
    pub fn first_range_error(&self) -> Option<&(usize, String)> {
        self.range_errors.first()
    }

    /// A description of what the parser found at its furthest failure.
    pub fn unexpected(&self) -> (usize, String) {
        let at = self.furthest.min(self.b.len());
        match self.src[at..].chars().next() {
            None => (at, "unexpected end of input".to_owned()),
            Some('\n') | Some('\r') => (at, "unexpected line break".to_owned()),
            Some(c) => (at, format!("unexpected '{c}'")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{FLOAT_OVERFLOW, float_is_finite};

    #[test]
    fn float_range_check_matches_the_correctly_rounded_parser() {
        let below = "179769313486231580793728971405303415079934132710037826936173778980444968292764750946649017977587207096330286416692887910946555547851940402630657488671505820681908902000708383676273854845817711531764475730270069855571366959622842914819860834936475292719074168444365510704342711559699508093042880177904174497791";
        let cases = [
            format!("{below}.9999999999"),
            format!("{FLOAT_OVERFLOW}.0"),
            format!("-{FLOAT_OVERFLOW}.0"),
            format!("000{below}.5"),
            format!("1{FLOAT_OVERFLOW}.0"),
            "0.5".to_owned(),
            "-0.0".to_owned(),
            format!("0.{}1", "0".repeat(400)),
            format!("9{}.0", "9".repeat(307)),
            format!("9{}.0", "9".repeat(308)),
        ];
        for c in cases {
            assert_eq!(float_is_finite(&c), c.parse::<f64>().unwrap().is_finite(), "{c}");
        }
    }
}
