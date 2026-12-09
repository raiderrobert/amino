//! A small JSON parser (RFC 8259) for records, so evaluating builds need no JSON dependency.
//!
//! It keeps what SPEC.md §8 needs and a general-purpose parser loses: every number's exact value, read from its
//! digits (§8.1), and strings holding an unpaired surrogate escape such as `"\ud800"`, which become
//! [`Json::NotScalar`] instead of an error (§8.2).

use crate::record::{Json, Number};

/// The deepest nesting of arrays and objects read into values. A value nested deeper is read as [`Json::Opaque`],
/// which conforms to no type and is ignored in an undeclared field (SPEC.md §8.1), rather than risk the stack; its
/// grammar is still checked.
pub const MAX_JSON_DEPTH: usize = 128;

/// Parses JSON text into a [`Json`] value.
pub fn parse(text: &str) -> Result<Json, String> {
    let mut p = P { b: text.as_bytes(), src: text, pos: 0, depth: 0 };
    let v = p.value()?;
    p.ws();
    if p.pos != p.b.len() {
        return Err(p.error("unexpected text after the value"));
    }
    Ok(v)
}

struct P<'a> {
    b: &'a [u8],
    src: &'a str,
    pos: usize,
    depth: usize,
}

impl P<'_> {
    fn error(&self, msg: &str) -> String {
        format!("invalid JSON at byte {}: {msg}", self.pos)
    }

    fn ws(&mut self) {
        while matches!(self.b.get(self.pos), Some(b' ' | b'\t' | b'\n' | b'\r')) {
            self.pos += 1;
        }
    }

    fn literal(&mut self, word: &str, v: Json) -> Result<Json, String> {
        if self.b[self.pos..].starts_with(word.as_bytes()) {
            self.pos += word.len();
            Ok(v)
        } else {
            Err(self.error("unknown literal"))
        }
    }

    fn value(&mut self) -> Result<Json, String> {
        self.ws();
        match self.b.get(self.pos) {
            Some(b'{') => self.nested(Self::object),
            Some(b'[') => self.nested(Self::array),
            Some(b'"') => self.string(),
            Some(b't') => self.literal("true", Json::Bool(true)),
            Some(b'f') => self.literal("false", Json::Bool(false)),
            Some(b'n') => self.literal("null", Json::Null),
            Some(b'-' | b'0'..=b'9') => self.number(),
            _ => Err(self.error("expected a value")),
        }
    }

    fn nested(&mut self, f: fn(&mut Self) -> Result<Json, String>) -> Result<Json, String> {
        if self.depth >= MAX_JSON_DEPTH {
            return self.skip();
        }
        self.depth += 1;
        let v = f(self);
        self.depth -= 1;
        v
    }

    /// Reads an array or object without recursing, checking its grammar with an explicit stack, and returns
    /// [`Json::Opaque`] for it.
    fn skip(&mut self) -> Result<Json, String> {
        let mut open: Vec<u8> = Vec::new();
        let mut want_value = true;
        loop {
            self.ws();
            let Some(&c) = self.b.get(self.pos) else { return Err(self.error("unterminated array or object")) };
            if want_value {
                match c {
                    b'[' | b'{' => {
                        open.push(c);
                        self.pos += 1;
                        self.ws();
                        let close = if c == b'[' { b']' } else { b'}' };
                        if self.b.get(self.pos) == Some(&close) {
                            self.pos += 1;
                            open.pop();
                            want_value = false;
                        } else if c == b'{' {
                            self.key()?;
                        }
                        if open.is_empty() {
                            return Ok(Json::Opaque);
                        }
                        continue;
                    }
                    _ => {
                        if let b'"' | b't' | b'f' | b'n' | b'-' | b'0'..=b'9' = c {
                            self.value()?;
                        } else {
                            return Err(self.error("expected a value"));
                        }
                        want_value = false;
                    }
                }
            } else {
                let top = *open.last().expect("inside a container");
                match (top, c) {
                    (_, b',') => {
                        self.pos += 1;
                        if top == b'{' {
                            self.key()?;
                        }
                        want_value = true;
                    }
                    (b'[', b']') | (b'{', b'}') => {
                        self.pos += 1;
                        open.pop();
                        if open.is_empty() {
                            return Ok(Json::Opaque);
                        }
                    }
                    (b'[', _) => return Err(self.error("expected , or ]")),
                    _ => return Err(self.error("expected , or }")),
                }
            }
        }
    }

    /// An object key and the colon after it.
    fn key(&mut self) -> Result<(), String> {
        self.ws();
        if self.b.get(self.pos) != Some(&b'"') {
            return Err(self.error("expected a key"));
        }
        self.string()?;
        self.ws();
        if self.b.get(self.pos) != Some(&b':') {
            return Err(self.error("expected :"));
        }
        self.pos += 1;
        Ok(())
    }

    fn array(&mut self) -> Result<Json, String> {
        self.pos += 1;
        let mut items = Vec::new();
        self.ws();
        if self.b.get(self.pos) == Some(&b']') {
            self.pos += 1;
            return Ok(Json::Array(items));
        }
        loop {
            items.push(self.value()?);
            self.ws();
            match self.b.get(self.pos) {
                Some(b',') => self.pos += 1,
                Some(b']') => {
                    self.pos += 1;
                    return Ok(Json::Array(items));
                }
                _ => return Err(self.error("expected , or ]")),
            }
        }
    }

    fn object(&mut self) -> Result<Json, String> {
        self.pos += 1;
        let mut entries = Vec::new();
        self.ws();
        if self.b.get(self.pos) == Some(&b'}') {
            self.pos += 1;
            return Ok(Json::Object(entries));
        }
        loop {
            self.ws();
            if self.b.get(self.pos) != Some(&b'"') {
                return Err(self.error("expected a key"));
            }
            let key = self.string()?;
            self.ws();
            if self.b.get(self.pos) != Some(&b':') {
                return Err(self.error("expected :"));
            }
            self.pos += 1;
            let value = self.value()?;
            if let Json::Str(k) = key {
                entries.push((k, value));
            }
            self.ws();
            match self.b.get(self.pos) {
                Some(b',') => self.pos += 1,
                Some(b'}') => {
                    self.pos += 1;
                    return Ok(Json::Object(entries));
                }
                _ => return Err(self.error("expected , or }")),
            }
        }
    }

    /// Four hexadecimal digits, exactly, as RFC 8259 §7 requires after `\\u`.
    fn hex4(&mut self) -> Result<u32, String> {
        let digits = self.b.get(self.pos..self.pos + 4).ok_or_else(|| self.error("short \\u escape"))?;
        let mut v = 0;
        for &d in digits {
            let n = (d as char).to_digit(16).ok_or_else(|| self.error("bad \\u escape"))?;
            v = v * 16 + n;
        }
        self.pos += 4;
        Ok(v)
    }

    /// A string. One holding an unpaired surrogate escape is [`Json::NotScalar`].
    fn string(&mut self) -> Result<Json, String> {
        self.pos += 1;
        let mut out = String::new();
        let mut scalar = true;
        let mut run = self.pos;
        loop {
            match self.b.get(self.pos) {
                None => return Err(self.error("unterminated string")),
                Some(b'"') => {
                    out.push_str(&self.src[run..self.pos]);
                    self.pos += 1;
                    return Ok(if scalar { Json::Str(out) } else { Json::NotScalar });
                }
                Some(&c) if c < 0x20 => return Err(self.error("control character in a string")),
                Some(b'\\') => {
                    out.push_str(&self.src[run..self.pos]);
                    self.pos += 1;
                    let esc = *self.b.get(self.pos).ok_or_else(|| self.error("unterminated escape"))?;
                    self.pos += 1;
                    match esc {
                        b'"' => out.push('"'),
                        b'\\' => out.push('\\'),
                        b'/' => out.push('/'),
                        b'b' => out.push('\u{8}'),
                        b'f' => out.push('\u{c}'),
                        b'n' => out.push('\n'),
                        b'r' => out.push('\r'),
                        b't' => out.push('\t'),
                        b'u' => {
                            let hi = self.hex4()?;
                            if (0xD800..0xDC00).contains(&hi) {
                                let pair = self.b[self.pos..].starts_with(b"\\u") && {
                                    let save = self.pos;
                                    self.pos += 2;
                                    match self.hex4() {
                                        Ok(lo) if (0xDC00..0xE000).contains(&lo) => {
                                            let c = 0x10000 + ((hi - 0xD800) << 10) + (lo - 0xDC00);
                                            out.push(char::from_u32(c).expect("a surrogate pair is a scalar value"));
                                            true
                                        }
                                        _ => {
                                            self.pos = save;
                                            false
                                        }
                                    }
                                };
                                if !pair {
                                    scalar = false;
                                }
                            } else {
                                match char::from_u32(hi) {
                                    Some(c) => out.push(c),
                                    None => scalar = false,
                                }
                            }
                        }
                        _ => return Err(self.error("unknown escape")),
                    }
                    run = self.pos;
                }
                Some(_) => self.pos += 1,
            }
        }
    }

    /// `-? int frac? exp?`, read exactly.
    fn number(&mut self) -> Result<Json, String> {
        let start = self.pos;
        let digits = |p: &mut Self| {
            let s = p.pos;
            while p.b.get(p.pos).is_some_and(u8::is_ascii_digit) {
                p.pos += 1;
            }
            p.pos > s
        };
        if self.b.get(self.pos) == Some(&b'-') {
            self.pos += 1;
        }
        if self.b.get(self.pos) == Some(&b'0') {
            self.pos += 1;
        } else if !digits(self) {
            return Err(self.error("expected digits"));
        }
        if self.b.get(self.pos) == Some(&b'.') {
            self.pos += 1;
            if !digits(self) {
                return Err(self.error("expected digits after ."));
            }
        }
        if matches!(self.b.get(self.pos), Some(b'e' | b'E')) {
            self.pos += 1;
            if matches!(self.b.get(self.pos), Some(b'+' | b'-')) {
                self.pos += 1;
            }
            if !digits(self) {
                return Err(self.error("expected exponent digits"));
            }
        }
        Number::parse(&self.src[start..self.pos]).map(Json::Number).ok_or_else(|| self.error("bad number"))
    }
}

#[cfg(test)]
mod tests {
    use super::parse;
    use crate::record::Json;

    #[test]
    fn parses_records() {
        let v = parse(r#" {"a": [1, 2.5, -0.0, 1e400, true, null], "b": "x\u00e9\ud83d\ude00\"", "c": {}} "#).unwrap();
        let Json::Object(entries) = v else { panic!() };
        assert_eq!(entries[1], ("b".into(), Json::Str("xé😀\"".into())));
        let Json::Array(items) = &entries[0].1 else { panic!() };
        let Json::Number(n) = items[3] else { panic!() };
        assert!(n.float.is_infinite() && n.exact.is_none());
        assert_eq!(parse(r#""a\ud800""#).unwrap(), Json::NotScalar);
        assert_eq!(parse(r#""\udc00\ud800""#).unwrap(), Json::NotScalar);
        for bad in
            ["", "[1,]", "{\"a\" 1}", "01", "1.", "\"\u{1}\"", "[1] 2", "tru", "\"\\x\"", r#""\u+041""#, r#""\u004""#]
        {
            assert!(parse(bad).is_err(), "{bad:?} should be rejected");
        }
        assert!(parse(&"[".repeat(200)).is_err());
        let deep = format!(r#"{{"a": 1, "junk": {}"x]"{}}}"#, "[".repeat(200), "]".repeat(200));
        let Json::Object(entries) = parse(&deep).unwrap() else { panic!() };
        assert_eq!(entries[1].0, "junk");
        let mut v = &entries[1].1;
        for _ in 0..127 {
            let Json::Array(items) = v else { panic!() };
            v = &items[0];
        }
        assert_eq!(v, &Json::Opaque);
        let deep = |inner: &str| format!("{}{inner}{}", "[".repeat(200), "]".repeat(200));
        for bad in [deep("1,,2"), deep("1 2"), deep("{\"a\" 1}"), deep("{1: 2}"), deep("]"), deep("[1}"), deep("tru")] {
            assert!(parse(&bad).is_err(), "{bad:?} should be rejected");
        }
        for good in [deep(r#"1, "x]", {"a": [true, null], "b": {}}, [], -2.5e3"#), deep("")] {
            assert!(parse(&good).is_ok(), "{good:?} should be accepted");
        }
        let Json::Number(zero) = parse("0e99999999999999999999").unwrap() else { panic!() };
        assert_eq!(zero.exact, Some(0));
    }
}
