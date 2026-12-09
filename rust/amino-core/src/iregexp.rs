//! A checking I-Regexp implementation (RFC 9485) for the `pattern` constraint (SPEC.md §5.6).
//!
//! [`translate`] checks a pattern against the ABNF of RFC 9485 §3 and rewrites it for a matcher: the `regex` crate,
//! whose matcher runs in time linear in the input as SPEC.md §12 recommends, or an ECMAScript `RegExp` with the `u`
//! flag, as RFC 9485 §5.3 describes. Both rewrites anchor the pattern at both ends.
//!
//! It also applies the limits of SPEC.md §5.11, so that every build, and every conforming host, accepts the same
//! patterns whatever its matcher: every range quantifier bound is at most [`MAX_BOUND`]; groups nest at most
//! [`MAX_GROUP_DEPTH`] deep; the product of the counts of nested range quantifiers is at most [`MAX_BOUND`], as RE2
//! and Go require; and the cost is at most [`MAX_COST`], so that the `regex` crate's size limit is never reached.
//! Each `\p` or `\P` escape costs 100, `.` costs 2, a character class costs 2 plus its items, other atoms cost 1, and
//! a quantifier multiplies the cost of its atom by the number of copies it asks for.

/// The largest number in a range quantifier, and the largest product of nested range quantifier counts.
pub const MAX_BOUND: u64 = 1_000;
/// The deepest nesting of groups.
pub const MAX_GROUP_DEPTH: usize = 32;
/// The largest cost a pattern may have.
pub const MAX_COST: u64 = 10_000;

const CATEGORY_COST: u64 = 100;

/// The cost of a piece of a pattern, and the largest product of range quantifier counts on a path inside it.
#[derive(Clone, Copy)]
struct Size {
    cost: u64,
    product: u64,
}

impl Size {
    const ONE: Size = Size { cost: 1, product: 1 };

    fn atom(cost: u64) -> Size {
        Size { cost, product: 1 }
    }

    /// Two sizes side by side, in a branch or as alternatives: costs add, and the largest product stays.
    fn beside(self, other: Size) -> Size {
        Size { cost: self.cost.saturating_add(other.cost), product: self.product.max(other.product) }
    }
}

/// The regular expression syntax to translate an I-Regexp into.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dialect {
    /// The `regex` crate.
    Regex,
    /// ECMAScript, for a `RegExp` constructed with the `u` flag.
    EcmaScript,
}

struct P {
    chars: Vec<char>,
    pos: usize,
    out: String,
    depth: usize,
    dialect: Dialect,
}

/// Checks that `pattern` is an I-Regexp within [`MAX_COST`] and returns an equivalent pattern in `dialect`.
pub fn translate(pattern: &str, dialect: Dialect) -> Result<String, String> {
    let mut p = P { chars: pattern.chars().collect(), pos: 0, out: String::from("^(?:"), depth: 0, dialect };
    let size = p.regexp()?;
    if p.pos != p.chars.len() {
        return Err(format!("unexpected '{}' at character {}", p.chars[p.pos], p.pos));
    }
    if size.product > MAX_BOUND {
        return Err(format!("nested range quantifiers multiply to {}; the limit is {MAX_BOUND}", size.product));
    }
    if size.cost > MAX_COST {
        return Err(format!("it has a cost of {}; the limit is {MAX_COST}", size.cost));
    }
    p.out.push_str(")$");
    Ok(p.out)
}

fn hex(out: &mut String, n: u32) {
    const DIGITS: &[u8; 16] = b"0123456789ABCDEF";
    let start = out.len();
    let mut n = n;
    loop {
        out.insert(start, DIGITS[(n & 0xF) as usize] as char);
        n >>= 4;
        if n == 0 {
            break;
        }
    }
}

fn is_normal_char(c: char) -> bool {
    let u = c as u32;
    matches!(u, 0x00..=0x27 | 0x2C | 0x2D | 0x2F..=0x3E | 0x40..=0x5A | 0x5E..=0x7A | 0x7E..=0xD7FF | 0xE000..=0x10FFFF)
}

fn is_cc_char(c: char) -> bool {
    let u = c as u32;
    matches!(u, 0x00..=0x2C | 0x2E..=0x5A | 0x5E..=0xD7FF | 0xE000..=0x10FFFF)
}

fn single_char_esc(c: char) -> Option<char> {
    match c {
        '(' | ')' | '*' | '+' | '-' | '.' | '?' | '[' | '\\' | ']' | '^' | '{' | '|' | '}' => Some(c),
        'n' => Some('\n'),
        'r' => Some('\r'),
        't' => Some('\t'),
        _ => None,
    }
}

fn is_category(s: &str) -> bool {
    let mut it = s.chars();
    let (Some(major), rest) = (it.next(), it.as_str()) else { return false };
    let minors = match major {
        'L' => "lmotu",
        'M' => "cen",
        'N' => "dlo",
        'P' => "cdefios",
        'Z' => "lps",
        'S' => "ckmo",
        'C' => "cfno",
        _ => return false,
    };
    rest.is_empty() || (rest.len() == 1 && minors.contains(rest))
}

impl P {
    fn peek(&self) -> Option<char> {
        self.chars.get(self.pos).copied()
    }

    fn peek_at(&self, k: usize) -> Option<char> {
        self.chars.get(self.pos + k).copied()
    }

    /// Writes one character as an escape both dialects read the same way, inside or outside a class.
    fn lit(&mut self, c: char) {
        self.out.push_str(match self.dialect {
            Dialect::Regex => "\\x{",
            Dialect::EcmaScript => "\\u{",
        });
        hex(&mut self.out, c as u32);
        self.out.push('}');
    }

    /// `i-regexp = branch *( "|" branch )`.
    fn regexp(&mut self) -> Result<Size, String> {
        let mut size = self.branch()?;
        while self.peek() == Some('|') {
            self.pos += 1;
            self.out.push('|');
            size = size.beside(self.branch()?);
        }
        Ok(size)
    }

    /// `branch = *piece`, with `piece = atom [ quantifier ]`.
    fn branch(&mut self) -> Result<Size, String> {
        let mut size = Size { cost: 0, product: 1 };
        while let Some(atom) = self.atom()? {
            let (copies, count) = self.quantifier()?;
            let product = match count {
                Some(c) if c > 0 => atom.product.saturating_mul(c),
                _ => atom.product,
            };
            size = size.beside(Size { cost: atom.cost.saturating_mul(copies), product });
        }
        Ok(size)
    }

    /// A quantifier, if one follows. Returns how many copies of its atom the cost counts, and the count SPEC.md
    /// §5.11 multiplies along nested range quantifiers: m for `{n,m}`, n for `{n}` and `{n,}`, none for `?`, `*`, `+`.
    fn quantifier(&mut self) -> Result<(u64, Option<u64>), String> {
        match self.peek() {
            Some(c @ ('*' | '+' | '?')) => {
                self.pos += 1;
                self.out.push(c);
                Ok((if c == '+' { 2 } else { 1 }, None))
            }
            Some('{') => {
                self.pos += 1;
                let n = self.quant_exact().ok_or("expected a number after {")?;
                let mut m: Option<Option<u64>> = None;
                if self.peek() == Some(',') {
                    self.pos += 1;
                    m = Some(self.quant_exact());
                }
                if self.peek() != Some('}') {
                    return Err("expected } to close the quantifier".into());
                }
                self.pos += 1;
                let too_big = |b: u64| b > MAX_BOUND;
                if too_big(n) || matches!(m, Some(Some(m)) if too_big(m)) {
                    return Err(format!("a range quantifier bound is over {MAX_BOUND}"));
                }
                self.out.push('{');
                self.out.push_str(&n.to_string());
                let (copies, count) = match m {
                    None => (n, n),
                    Some(None) => {
                        self.out.push(',');
                        (n + 1, n)
                    }
                    Some(Some(m)) => {
                        if m < n {
                            return Err(format!("quantifier {{{n},{m}}} has its maximum below its minimum"));
                        }
                        self.out.push(',');
                        self.out.push_str(&m.to_string());
                        (m, m)
                    }
                };
                self.out.push('}');
                Ok((copies, Some(count)))
            }
            _ => Ok((1, None)),
        }
    }

    fn quant_exact(&mut self) -> Option<u64> {
        let start = self.pos;
        let mut n = 0u64;
        while let Some(d) = self.peek().and_then(|c| c.to_digit(10)) {
            n = n.saturating_mul(10).saturating_add(u64::from(d));
            self.pos += 1;
        }
        (self.pos > start).then_some(n)
    }

    /// `atom = NormalChar / charClass / ( "(" i-regexp ")" )`. Returns its size, or `None` when no atom starts here.
    fn atom(&mut self) -> Result<Option<Size>, String> {
        let Some(c) = self.peek() else { return Ok(None) };
        match c {
            '(' => {
                self.depth += 1;
                if self.depth > MAX_GROUP_DEPTH {
                    return Err(format!("groups nest deeper than {MAX_GROUP_DEPTH}"));
                }
                self.pos += 1;
                self.out.push_str("(?:");
                let size = self.regexp()?;
                if self.peek() != Some(')') {
                    return Err("expected ) to close the group".into());
                }
                self.pos += 1;
                self.out.push(')');
                self.depth -= 1;
                Ok(Some(size))
            }
            '.' => {
                self.pos += 1;
                self.out.push_str("[^\\n\\r]");
                Ok(Some(Size::atom(2)))
            }
            '\\' => {
                let (_, cost) = self.escape(false)?;
                Ok(Some(Size::atom(cost)))
            }
            '[' => self.class_expr().map(|c| Some(Size::atom(c))),
            c if is_normal_char(c) => {
                self.pos += 1;
                self.lit(c);
                Ok(Some(Size::ONE))
            }
            _ => Ok(None),
        }
    }

    /// `SingleCharEsc / charClassEsc`. Returns the escaped character of a single-character escape, for ranges,
    /// and the escape's cost. In a class, a single-character escape is left for the caller to write.
    fn escape(&mut self, in_class: bool) -> Result<(Option<char>, u64), String> {
        let next = self.peek_at(1).ok_or("trailing backslash")?;
        if next == 'p' || next == 'P' {
            if self.peek_at(2) != Some('{') {
                return Err(format!("expected {{ after \\{next}"));
            }
            let start = self.pos + 3;
            let mut end = start;
            while self.chars.get(end).is_some_and(|&c| c != '}') {
                end += 1;
            }
            if end >= self.chars.len() {
                return Err("unterminated category escape".into());
            }
            let name: String = self.chars[start..end].iter().collect();
            if !is_category(&name) {
                return Err(format!("\\{next}{{{name}}} is not a general category I-Regexp allows"));
            }
            self.pos = end + 1;
            self.out.push('\\');
            self.out.push(next);
            self.out.push('{');
            self.out.push_str(&name);
            self.out.push('}');
            return Ok((None, CATEGORY_COST));
        }
        match single_char_esc(next) {
            Some(ch) => {
                self.pos += 2;
                if !in_class {
                    self.lit(ch);
                }
                Ok((Some(ch), 1))
            }
            None => Err(format!("\\{next} is not an I-Regexp escape")),
        }
    }

    /// `charClassExpr = "[" [ "^" ] ( "-" / CCE1 ) *CCE1 [ "-" ] "]"`, excluding `[^]`.
    fn class_expr(&mut self) -> Result<u64, String> {
        self.pos += 1;
        self.out.push('[');
        if self.peek() == Some('^') {
            if self.peek_at(1) == Some(']') {
                return Err("[^] is not allowed".into());
            }
            self.pos += 1;
            self.out.push('^');
        }
        let mut cost = 2u64;
        let mut items = 0;
        if self.peek() == Some('-') {
            self.pos += 1;
            self.lit('-');
            items += 1;
            cost += 1;
        }
        while let Some(c) = self.cce1()? {
            items += 1;
            cost = cost.saturating_add(c);
        }
        if self.peek() == Some('-') && items > 0 {
            self.pos += 1;
            self.lit('-');
            cost += 1;
        }
        if items == 0 {
            return Err("empty character class".into());
        }
        if self.peek() != Some(']') {
            return Err("expected ] to close the character class".into());
        }
        self.pos += 1;
        self.out.push(']');
        Ok(cost)
    }

    /// `CCchar` as a character, if one starts here.
    fn cc_char(&mut self) -> Result<Option<char>, String> {
        match self.peek() {
            Some('\\') if !matches!(self.peek_at(1), Some('p' | 'P')) => Ok(self.escape(true)?.0),
            Some(c) if is_cc_char(c) => {
                self.pos += 1;
                Ok(Some(c))
            }
            _ => Ok(None),
        }
    }

    /// `CCE1 = ( CCchar [ "-" CCchar ] ) / charClassEsc`. Returns its cost, or `None` when none starts here.
    fn cce1(&mut self) -> Result<Option<u64>, String> {
        if self.peek() == Some('\\') && matches!(self.peek_at(1), Some('p' | 'P')) {
            return Ok(Some(self.escape(true)?.1));
        }
        let Some(a) = self.cc_char()? else { return Ok(None) };
        if self.peek() == Some('-') {
            let save = self.pos;
            self.pos += 1;
            match self.cc_char()? {
                Some(b) => {
                    if b < a {
                        return Err(format!("range '{a}'-'{b}' is out of order"));
                    }
                    self.lit(a);
                    self.out.push('-');
                    self.lit(b);
                    return Ok(Some(1));
                }
                None => self.pos = save,
            }
        }
        self.lit(a);
        Ok(Some(1))
    }
}

#[cfg(test)]
mod tests {
    use super::{Dialect, translate};

    #[test]
    fn accepts_i_regexps_within_the_limits() {
        for p in [
            "[A-Z]{2}",
            "",
            "a|",
            "()",
            "a*b+c?",
            "x{2,}",
            "x{2,5}",
            "\\p{Lu}+",
            "[^a-z]",
            "[-a]",
            "[a-]",
            "\\.",
            "[\\p{L}\\-]",
            "^$",
            "\\p{L}{100}",
            "a{1000}",
            "a{0001000}",
            "(a{10}){100}",
            "((a{1000}){0}){1}",
            "(\\p{L}{50})+",
            "((((((((((((((((((((((((((((((((a))))))))))))))))))))))))))))))))",
        ] {
            assert!(translate(p, Dialect::Regex).is_ok(), "{p}: {:?}", translate(p, Dialect::Regex));
        }
    }

    #[test]
    fn rejects_other_syntax_and_patterns_over_the_limits() {
        for p in [
            "(?=a)a",
            "\\d",
            "\\w+",
            "[^]",
            "a{,3}",
            "a{3,2}",
            "[z-a]",
            "(a",
            "a)",
            "[a",
            "\\p{IsBasicLatin}",
            "*",
            "a**",
            "[[]",
            "\\p{L}{101}",
            "a{1001}",
            "a{0,1001}",
            "a{1001,}",
            "(){4294967296}",
            "a{99999999999999999999999}",
            "(a{100}){100}",
            "(a{10}){101}",
            "((a{100}){0}){11}",
            "(\\p{L}{50})+a",
            "(((((((((((((((((((((((((((((((((a)))))))))))))))))))))))))))))))))",
        ] {
            assert!(translate(p, Dialect::Regex).is_err(), "{p} should be rejected");
        }
    }

    #[test]
    fn dialects_differ_only_in_character_escapes() {
        let r = translate("[a-c]\\.\\p{Lu}{2,}.", Dialect::Regex).unwrap();
        let e = translate("[a-c]\\.\\p{Lu}{2,}.", Dialect::EcmaScript).unwrap();
        assert_eq!(r, "^(?:[\\x{61}-\\x{63}]\\x{2E}\\p{Lu}{2,}[^\\n\\r])$");
        assert_eq!(e, r.replace("\\x{", "\\u{"));
    }

    #[cfg(feature = "regex")]
    #[test]
    fn every_pattern_within_the_limits_compiles_with_the_regex_crate() {
        for p in [
            "\\P{C}{100}",
            "\\P{L}{100}",
            "\\p{Cn}{100}",
            "[\\P{L}\\P{N}]{49}",
            "[^\\p{L}]{98}",
            "(\\P{C}|\\P{L}){50}",
            "(\\p{L}|\\p{N}){50}",
            "((\\p{L}){10}){10}",
            "(\\P{C}{10}){10}",
            "[^a]{1000}[^a]{1000}[^a]{1000}",
            ".{1000}.{1000}.{1000}.{1000}.{1000}",
            "a{1000}a{1000}a{1000}a{1000}a{1000}a{1000}a{1000}a{1000}a{1000}a{1000}",
            "(\\P{C}{50})+",
            "(\\P{C}{99})*",
            "(a{10}){100}",
        ] {
            let translated = translate(p, Dialect::Regex).unwrap_or_else(|e| panic!("{p}: {e}"));
            assert!(regex::Regex::new(&translated).is_ok(), "{p} did not compile");
        }
    }
}
