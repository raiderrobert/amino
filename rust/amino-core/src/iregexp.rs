//! A checking I-Regexp implementation (RFC 9485) for the `pattern` constraint (SPEC.md §5.6).
//!
//! [`translate`] checks a pattern against the ABNF of RFC 9485 §3 and rewrites it for the `regex` crate, whose
//! matcher runs in time linear in the input, as SPEC.md §12 recommends.

struct P {
    chars: Vec<char>,
    pos: usize,
    out: String,
    depth: usize,
}

const MAX_GROUP_DEPTH: usize = 64;

/// Checks that `pattern` is an I-Regexp and returns an equivalent `regex` crate pattern anchored at both ends.
pub fn translate(pattern: &str) -> Result<String, String> {
    let mut p = P { chars: pattern.chars().collect(), pos: 0, out: String::from("^(?:"), depth: 0 };
    p.regexp()?;
    if p.pos != p.chars.len() {
        return Err(format!("unexpected {:?} at character {}", p.chars[p.pos], p.pos));
    }
    p.out.push_str(")$");
    Ok(p.out)
}

fn lit(out: &mut String, c: char) {
    out.push_str(&format!("\\x{{{:X}}}", c as u32));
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

    /// `i-regexp = branch *( "|" branch )`.
    fn regexp(&mut self) -> Result<(), String> {
        self.branch()?;
        while self.peek() == Some('|') {
            self.pos += 1;
            self.out.push('|');
            self.branch()?;
        }
        Ok(())
    }

    /// `branch = *piece`, with `piece = atom [ quantifier ]`.
    fn branch(&mut self) -> Result<(), String> {
        while self.atom()? {
            self.quantifier()?;
        }
        Ok(())
    }

    fn quantifier(&mut self) -> Result<(), String> {
        match self.peek() {
            Some(c @ ('*' | '+' | '?')) => {
                self.pos += 1;
                self.out.push(c);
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
                match m {
                    None => self.out.push_str(&format!("{{{n}}}")),
                    Some(None) => self.out.push_str(&format!("{{{n},}}")),
                    Some(Some(m)) => {
                        if m < n {
                            return Err(format!("quantifier {{{n},{m}}} has its maximum below its minimum"));
                        }
                        self.out.push_str(&format!("{{{n},{m}}}"));
                    }
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn quant_exact(&mut self) -> Option<u64> {
        let start = self.pos;
        while self.peek().is_some_and(|c| c.is_ascii_digit()) {
            self.pos += 1;
        }
        if self.pos == start {
            return None;
        }
        self.chars[start..self.pos].iter().collect::<String>().parse().ok().or(Some(u64::MAX))
    }

    /// `atom = NormalChar / charClass / ( "(" i-regexp ")" )`. Returns false when no atom starts here.
    fn atom(&mut self) -> Result<bool, String> {
        let Some(c) = self.peek() else { return Ok(false) };
        match c {
            '(' => {
                self.depth += 1;
                if self.depth > MAX_GROUP_DEPTH {
                    return Err(format!("groups nest deeper than {MAX_GROUP_DEPTH}"));
                }
                self.pos += 1;
                self.out.push_str("(?:");
                self.regexp()?;
                if self.peek() != Some(')') {
                    return Err("expected ) to close the group".into());
                }
                self.pos += 1;
                self.out.push(')');
                self.depth -= 1;
                Ok(true)
            }
            '.' => {
                self.pos += 1;
                self.out.push_str("[^\\n\\r]");
                Ok(true)
            }
            '\\' => {
                self.escape(false)?;
                Ok(true)
            }
            '[' => {
                self.class_expr()?;
                Ok(true)
            }
            c if is_normal_char(c) => {
                self.pos += 1;
                lit(&mut self.out, c);
                Ok(true)
            }
            _ => Ok(false),
        }
    }

    /// `SingleCharEsc / charClassEsc`. In a class, a single-character escape returns its character for ranges.
    fn escape(&mut self, in_class: bool) -> Result<Option<char>, String> {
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
            self.out.push_str(&format!("\\{next}{{{name}}}"));
            return Ok(None);
        }
        match single_char_esc(next) {
            Some(ch) => {
                self.pos += 2;
                if !in_class {
                    lit(&mut self.out, ch);
                }
                Ok(Some(ch))
            }
            None => Err(format!("\\{next} is not an I-Regexp escape")),
        }
    }

    /// `charClassExpr = "[" [ "^" ] ( "-" / CCE1 ) *CCE1 [ "-" ] "]"`, excluding `[^]`.
    fn class_expr(&mut self) -> Result<(), String> {
        self.pos += 1;
        self.out.push('[');
        if self.peek() == Some('^') {
            if self.peek_at(1) == Some(']') {
                return Err("[^] is not allowed".into());
            }
            self.pos += 1;
            self.out.push('^');
        }
        let mut items = 0;
        if self.peek() == Some('-') {
            self.pos += 1;
            lit(&mut self.out, '-');
            items += 1;
        }
        while self.cce1()? {
            items += 1;
        }
        if self.peek() == Some('-') && items > 0 {
            self.pos += 1;
            lit(&mut self.out, '-');
        }
        if items == 0 {
            return Err("empty character class".into());
        }
        if self.peek() != Some(']') {
            return Err("expected ] to close the character class".into());
        }
        self.pos += 1;
        self.out.push(']');
        Ok(())
    }

    /// `CCchar` as a character, if one starts here.
    fn cc_char(&mut self) -> Result<Option<char>, String> {
        match self.peek() {
            Some('\\') if !matches!(self.peek_at(1), Some('p' | 'P')) => self.escape(true),
            Some(c) if is_cc_char(c) => {
                self.pos += 1;
                Ok(Some(c))
            }
            _ => Ok(None),
        }
    }

    /// `CCE1 = ( CCchar [ "-" CCchar ] ) / charClassEsc`.
    fn cce1(&mut self) -> Result<bool, String> {
        if self.peek() == Some('\\') && matches!(self.peek_at(1), Some('p' | 'P')) {
            self.escape(true)?;
            return Ok(true);
        }
        let Some(a) = self.cc_char()? else { return Ok(false) };
        if self.peek() == Some('-') {
            let save = self.pos;
            self.pos += 1;
            match self.cc_char()? {
                Some(b) => {
                    if b < a {
                        return Err(format!("range {a:?}-{b:?} is out of order"));
                    }
                    lit(&mut self.out, a);
                    self.out.push('-');
                    lit(&mut self.out, b);
                    return Ok(true);
                }
                None => self.pos = save,
            }
        }
        lit(&mut self.out, a);
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::translate;

    #[test]
    fn accepts_i_regexps() {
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
        ] {
            assert!(translate(p).is_ok(), "{p}: {:?}", translate(p));
        }
    }

    #[test]
    fn rejects_other_syntax() {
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
        ] {
            assert!(translate(p).is_err(), "{p} should be rejected");
        }
    }
}
