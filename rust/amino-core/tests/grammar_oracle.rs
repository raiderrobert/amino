//! Ties the hand-written parsers to the normative grammars.
//!
//! The test reads spec/grammar/rules.peg and spec/grammar/schema.peg, translates them mechanically into pest
//! syntax, and runs them on pest's grammar VM. That oracle must agree with the hand-written parsers on every corpus
//! text and on many generated ones: corpus texts with random edits, and random token sequences.

use std::fs;
use std::path::{Path, PathBuf};

use amino_core::expr::ops::{STANDARD, derive_levels};
use amino_core::expr::parse::matches_grammar as expr_matches;
use amino_core::schema::parse::matches_grammar as schema_matches;
use pest_vm::Vm;
use serde_json::Value;

fn spec() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../spec")
}

fn pest_char(c: char) -> String {
    if c.is_ascii_alphanumeric() { c.to_string() } else { format!("\\u{{{:02X}}}", c as u32) }
}

fn read_escape(chars: &[char], i: &mut usize) -> char {
    let c = chars[*i];
    *i += 1;
    match c {
        't' => '\t',
        'n' => '\n',
        'r' => '\r',
        'u' | 'U' => {
            let n = if c == 'u' { 4 } else { 8 };
            let hex: String = chars[*i..*i + n].iter().collect();
            *i += n;
            char::from_u32(u32::from_str_radix(&hex, 16).unwrap()).unwrap()
        }
        other => other,
    }
}

/// Translates one PEG rule body (Ford 2004 notation, as SPEC.md §2.3 defines it) into a pest expression.
fn translate_expr(body: &str) -> String {
    let chars: Vec<char> = body.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    let mut prev_ends_primary = false;
    while i < chars.len() {
        let c = chars[i];
        if c.is_whitespace() {
            i += 1;
            continue;
        }
        let starts_primary =
            c.is_ascii_alphabetic() || c == '_' || matches!(c, '\'' | '"' | '[' | '.' | '(' | '!' | '&');
        if prev_ends_primary && starts_primary {
            out.push_str(" ~ ");
        }
        match c {
            '\'' | '"' => {
                i += 1;
                let mut s = String::new();
                while chars[i] != c {
                    if chars[i] == '\\' {
                        i += 1;
                        s.push(read_escape(&chars, &mut i));
                    } else {
                        s.push(chars[i]);
                        i += 1;
                    }
                }
                i += 1;
                out.push('"');
                for ch in s.chars() {
                    out.push_str(&pest_char(ch));
                }
                out.push('"');
                prev_ends_primary = true;
            }
            '[' => {
                i += 1;
                let mut alts = Vec::new();
                while chars[i] != ']' {
                    let lo = if chars[i] == '\\' {
                        i += 1;
                        read_escape(&chars, &mut i)
                    } else {
                        i += 1;
                        chars[i - 1]
                    };
                    if chars[i] == '-' && chars[i + 1] != ']' {
                        i += 1;
                        let hi = if chars[i] == '\\' {
                            i += 1;
                            read_escape(&chars, &mut i)
                        } else {
                            i += 1;
                            chars[i - 1]
                        };
                        alts.push(format!("'{}'..'{}'", pest_char(lo), pest_char(hi)));
                    } else {
                        alts.push(format!("\"{}\"", pest_char(lo)));
                    }
                }
                i += 1;
                out.push_str(&format!("({})", alts.join(" | ")));
                prev_ends_primary = true;
            }
            '.' => {
                i += 1;
                out.push_str("ANY");
                prev_ends_primary = true;
            }
            '/' => {
                i += 1;
                out.push_str(" | ");
                prev_ends_primary = false;
            }
            '(' | '!' | '&' => {
                i += 1;
                out.push(c);
                prev_ends_primary = false;
            }
            ')' | '*' | '+' | '?' => {
                i += 1;
                out.push(c);
                prev_ends_primary = true;
            }
            _ => {
                let start = i;
                while i < chars.len() && (chars[i].is_ascii_alphanumeric() || chars[i] == '_') {
                    i += 1;
                }
                let name: String = chars[start..i].iter().collect();
                out.push_str("p_");
                out.push_str(&name);
                prev_ends_primary = true;
            }
        }
    }
    out
}

/// Translates a whole PEG file into a pest grammar. Rule names get a `p_` prefix so none collides with pest's
/// built-in rules or Rust keywords.
fn translate_grammar(peg: &str) -> String {
    let mut rules: Vec<(String, String)> = Vec::new();
    for line in peg.lines() {
        let t = line.trim();
        if t.is_empty() || t.starts_with('#') {
            continue;
        }
        if let Some((name, body)) = t.split_once("<-") {
            rules.push((name.trim().to_owned(), body.trim().to_owned()));
        } else {
            rules.last_mut().unwrap().1.push_str(&format!(" {t}"));
        }
    }
    rules.iter().map(|(n, b)| format!("p_{n} = {{ {} }}\n", translate_expr(b))).collect()
}

struct Oracle {
    vm: Vm,
    start: String,
}

impl Oracle {
    fn load(file: &str, start: &str) -> Oracle {
        let peg = fs::read_to_string(spec().join("grammar").join(file)).unwrap();
        let grammar = translate_grammar(&peg);
        let (_, rules) = pest_meta::parse_and_optimize(&grammar).unwrap_or_else(|e| panic!("{grammar}\n{e:?}"));
        Oracle { vm: Vm::new(rules), start: format!("p_{start}") }
    }

    fn accepts(&self, text: &str) -> bool {
        self.vm.parse(&self.start, text).is_ok()
    }
}

/// A small deterministic generator, so failures reproduce.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }

    fn pick<'a>(&mut self, items: &[&'a str]) -> &'a str {
        items[self.below(items.len())]
    }
}

fn expand(expr: &str) -> String {
    if let Some(n) = expr.strip_prefix("@deep:") {
        let n: usize = n.parse().unwrap();
        return format!("{}score > 1{}", "(".repeat(n), ")".repeat(n));
    }
    if let Some(n) = expr.strip_prefix("@long:") {
        let n: usize = n.parse().unwrap();
        return format!("score > 1{}", " ".repeat(n - 9));
    }
    expr.to_owned()
}

fn corpus_texts() -> (Vec<String>, Vec<String>) {
    let mut exprs = Vec::new();
    let mut schemas = Vec::new();
    for kind in ["schema", "parse", "eval"] {
        for entry in fs::read_dir(spec().join("conformance").join(kind)).unwrap() {
            let doc: Value = serde_json::from_str(&fs::read_to_string(entry.unwrap().path()).unwrap()).unwrap();
            if let Some(s) = doc.get("schema").and_then(Value::as_str) {
                schemas.push(s.to_owned());
            }
            for case in doc["cases"].as_array().unwrap() {
                if let Some(s) = case.get("schema").and_then(Value::as_str) {
                    schemas.push(s.to_owned());
                }
                if let Some(e) = case.get("expression").and_then(Value::as_str) {
                    let e = expand(e);
                    if !e.starts_with("((((((((((") {
                        exprs.push(e);
                    }
                }
            }
        }
    }
    (exprs, schemas)
}

const EXPR_TOKENS: &[&str] = &[
    "score",
    "name",
    "meta",
    "tier",
    "lower",
    "f",
    "internal",
    "notx",
    "x_1",
    "_",
    "and",
    "or",
    "not",
    "in",
    "not in",
    "contains",
    "true",
    "false",
    "AND",
    "struct",
    "List",
    "=",
    "!=",
    "<",
    ">",
    "<=",
    ">=",
    "!",
    "^",
    "(",
    ")",
    "[",
    "]",
    ",",
    ".",
    "'",
    "\"",
    "0",
    "-5",
    "1.5",
    "007",
    ".5",
    "1e3",
    "5.",
    "-",
    "'a b'",
    "''",
    "'it''s'",
    "\u{e9}",
    "'\u{1f600}'",
];
const SCHEMA_TOKENS: &[&str] = &[
    "a", "b", "Meta", "score", "Int", "Float", "Str", "Bool", "email", "List", "struct", "in", ":", "?", "|", "[", "]",
    "{", "}", "(", ")", ",", "->", "#", "# c", "\n", "\r\n", "\r", "min", "max", "pattern", "oneOf", "'x'", "\"x\"",
    "1", "-2", "0.5", "true", "[1, 2]", "  ", "\t",
];
const SEPARATORS: &[&str] = &["", " ", " ", " ", "\t", "  ", "\n"];

fn soup(rng: &mut Rng, tokens: &[&str]) -> String {
    let n = 1 + rng.below(10);
    let mut s = String::new();
    for _ in 0..n {
        s.push_str(rng.pick(tokens));
        s.push_str(rng.pick(SEPARATORS));
    }
    s
}

fn mutate(rng: &mut Rng, text: &str, tokens: &[&str]) -> String {
    let mut chars: Vec<char> = text.chars().collect();
    for _ in 0..1 + rng.below(3) {
        let at = if chars.is_empty() { 0 } else { rng.below(chars.len() + 1) };
        match rng.below(3) {
            0 if at < chars.len() => {
                chars.remove(at);
            }
            1 if at < chars.len() => {
                let t: Vec<char> = rng.pick(tokens).chars().collect();
                chars.splice(at..at + 1, t);
            }
            _ => {
                let t: Vec<char> = rng.pick(tokens).chars().collect();
                chars.splice(at..at, t);
            }
        }
    }
    chars.into_iter().collect()
}

fn check_agreement(
    label: &str,
    texts: impl IntoIterator<Item = String>,
    oracle: &Oracle,
    ours: impl Fn(&str) -> bool,
) -> (usize, usize) {
    let mut accepted = 0;
    let mut total = 0;
    let mut disagreements = Vec::new();
    for t in texts {
        let (o, h) = (oracle.accepts(&t), ours(&t));
        total += 1;
        accepted += usize::from(o);
        if o != h {
            disagreements.push(format!("{t:?}: grammar {o}, parser {h}"));
        }
    }
    assert!(
        disagreements.is_empty(),
        "{label}: {} disagreements, first: {:#?}",
        disagreements.len(),
        &disagreements[..disagreements.len().min(10)]
    );
    println!("{label}: {total} texts agree ({accepted} well formed)");
    (total, accepted)
}

#[test]
fn expression_parser_agrees_with_rules_peg() {
    let oracle = Oracle::load("rules.peg", "expression");
    let levels = derive_levels(&STANDARD);
    let ours = |t: &str| expr_matches(t, &levels);
    let (exprs, _) = corpus_texts();
    check_agreement("rules.peg corpus", exprs.clone(), &oracle, ours);

    let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
    let mutated: Vec<String> = (0..50_000).map(|i| mutate(&mut rng, &exprs[i % exprs.len()], EXPR_TOKENS)).collect();
    check_agreement("rules.peg mutated corpus", mutated, &oracle, ours);
    let soups: Vec<String> = (0..50_000).map(|_| soup(&mut rng, EXPR_TOKENS)).collect();
    check_agreement("rules.peg token soup", soups, &oracle, ours);
}

#[test]
fn schema_parser_agrees_with_schema_peg() {
    let oracle = Oracle::load("schema.peg", "schema");
    let (_, schemas) = corpus_texts();
    check_agreement("schema.peg corpus", schemas.clone(), &oracle, schema_matches);

    let mut rng = Rng(0x2545_f491_4f6c_dd1d);
    let mutated: Vec<String> =
        (0..50_000).map(|i| mutate(&mut rng, &schemas[i % schemas.len()], SCHEMA_TOKENS)).collect();
    check_agreement("schema.peg mutated corpus", mutated, &oracle, schema_matches);
    let soups: Vec<String> = (0..50_000).map(|_| soup(&mut rng, SCHEMA_TOKENS)).collect();
    check_agreement("schema.peg token soup", soups, &oracle, schema_matches);
}
