//! Ties the hand-written parsers to the normative grammars.
//!
//! The test reads spec/grammar/rules.peg and spec/grammar/schema.peg, translates them mechanically into pest
//! syntax, and runs them on pest's grammar VM. That oracle must agree with the hand-written parsers on every corpus
//! text and on many generated ones: corpus texts with random edits, and random token sequences. For a parse file
//! that declares custom operators, the test derives the grammar from rules.peg by the construction of SPEC.md §6.5,
//! written here from the spec independently of the parser, and checks the parser against that.

use std::fs;
use std::path::{Path, PathBuf};

use amino_core::expr::ops::{Fixity, OperatorDef, operator_set};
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

/// Splits a PEG file into its rules, in order. Continuation lines belong to the rule above them.
fn peg_rules(peg: &str) -> Vec<(String, String)> {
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
    rules
}

/// Translates PEG rules into a pest grammar. Rule names get a `p_` prefix so none collides with pest's built-in
/// rules or Rust keywords.
fn translate_rules(rules: &[(String, String)]) -> String {
    rules.iter().map(|(n, b)| format!("p_{n} = {{ {} }}\n", translate_expr(b))).collect()
}

/// An operator as SPEC.md §6.5 describes it, for deriving a grammar.
struct OpSpec {
    token: String,
    prefix: bool,
    binding_power: u32,
    associativity: &'static str,
    builtin: bool,
}

fn builtin_ops() -> Vec<OpSpec> {
    let mut ops = vec![
        OpSpec { token: "or".into(), prefix: false, binding_power: 10, associativity: "left", builtin: true },
        OpSpec { token: "and".into(), prefix: false, binding_power: 20, associativity: "left", builtin: true },
        OpSpec { token: "not".into(), prefix: true, binding_power: 30, associativity: "", builtin: true },
    ];
    for t in ["=", "!=", "<", ">", "<=", ">=", "in", "not in", "contains"] {
        ops.push(OpSpec { token: t.into(), prefix: false, binding_power: 40, associativity: "none", builtin: true });
    }
    ops
}

fn is_symbol(t: &str) -> bool {
    !t.bytes().any(|b| b.is_ascii_alphabetic() || b == b' ')
}

fn peg_literal(t: &str) -> String {
    format!("'{}'", t.replace('\\', "\\\\").replace('\'', "\\'"))
}

/// The grammar SPEC.md §6.5 derives from rules.peg for an operator set.
fn derive(base: &[(String, String)], customs: Vec<OpSpec>) -> Vec<(String, String)> {
    let mut ops = builtin_ops();
    for c in customs {
        if !ops.iter().any(|o| o.token == c.token && o.prefix == c.prefix) {
            ops.push(c);
        }
    }
    let mut bps: Vec<u32> = ops.iter().map(|o| o.binding_power).collect();
    bps.sort_unstable();
    bps.dedup();
    let symbols: Vec<&str> = ops.iter().map(|o| o.token.as_str()).filter(|t| is_symbol(t)).collect();
    let named = |t: &str| match t {
        "or" => Some("OR"),
        "and" => Some("AND"),
        "not" => Some("NOT"),
        "in" => Some("IN"),
        "not in" => Some("NOT_IN"),
        "contains" => Some("CONTAINS"),
        _ => None,
    };
    let replaced = ["expression", "or_expr", "and_expr", "not_expr", "cmp_expr", "cmp_op"];
    let mut rules: Vec<(String, String)> = vec![("expression".into(), "s level_1 s eof".into())];
    let n = bps.len();
    for (k, bp) in bps.iter().enumerate() {
        let members: Vec<&OpSpec> = ops.iter().filter(|o| o.binding_power == *bp).collect();
        let in_choice: Vec<&str> = members.iter().map(|o| o.token.as_str()).collect();
        let mut ordered: Vec<&&OpSpec> = members.iter().collect();
        ordered.sort_by_key(|o| {
            if is_symbol(&o.token) {
                (0, usize::MAX - o.token.len())
            } else if o.token == "not in" {
                (1, 0)
            } else {
                (2, 0)
            }
        });
        let alternatives: Vec<String> = ordered
            .iter()
            .map(|o| {
                let t = o.token.as_str();
                if let Some(rule) = named(t) {
                    rule.to_owned()
                } else if is_symbol(t) {
                    let mut alt = peg_literal(t);
                    for u in &symbols {
                        if u.len() > t.len() && u.starts_with(t) && !in_choice.contains(u) {
                            alt.push_str(&format!(" !{}", peg_literal(&u[t.len()..])));
                        }
                    }
                    alt
                } else if o.prefix && !o.builtin {
                    format!("{} !id_cont !'('", peg_literal(t))
                } else {
                    format!("{} !id_cont", peg_literal(t))
                }
            })
            .collect();
        let me = format!("level_{}", k + 1);
        let next = if k + 1 == n { "operand".to_owned() } else { format!("level_{}", k + 2) };
        let op = format!("op_{}", k + 1);
        let body = match (members[0].prefix, members[0].associativity, *bp) {
            (true, _, _) => format!("{op} s {me} / {next}"),
            (false, "left", _) => format!("{next} (s {op} s {next})*"),
            (false, "right", _) => format!("{next} (s {op} s {me})?"),
            (false, _, 40) => format!("{next} (s {op} s {next} / s presence)?"),
            (false, _, _) => format!("{next} (s {op} s {next})?"),
        };
        rules.push((me, body));
        rules.push((op, alternatives.join(" / ")));
    }
    for (name, body) in base {
        if !replaced.contains(&name.as_str()) {
            rules.push((name.clone(), body.replace("or_expr", "level_1")));
        }
    }
    rules
}

struct Oracle {
    vm: Vm,
    start: String,
}

impl Oracle {
    fn from_rules(rules: &[(String, String)], start: &str) -> Oracle {
        let grammar = translate_rules(rules);
        let (_, compiled) = pest_meta::parse_and_optimize(&grammar).unwrap_or_else(|e| panic!("{grammar}\n{e:?}"));
        Oracle { vm: Vm::new(compiled), start: format!("p_{start}") }
    }

    fn load(file: &str, start: &str) -> Oracle {
        Oracle::from_rules(&peg_rules(&fs::read_to_string(spec().join("grammar").join(file)).unwrap()), start)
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
    let parts: Vec<&str> = expr.splitn(3, ':').collect();
    let n = |s: &str| s.parse::<usize>().unwrap();
    match parts.as_slice() {
        ["@deep", c] => format!("{}score > 1{}", "(".repeat(n(c)), ")".repeat(n(c))),
        ["@deep", c, t] => format!("{}{t}{}", "(".repeat(n(c)), ")".repeat(n(c))),
        ["@open", c, t] => format!("{}{t}", "(".repeat(n(c))),
        ["@long", c] => format!("score > 1{}", " ".repeat(n(c) - 9)),
        ["@long", c, t] => format!("score > 1{}{t}", " ".repeat(n(c) - 9 - t.len())),
        _ => expr.to_owned(),
    }
}

struct Corpus {
    exprs: Vec<String>,
    schemas: Vec<String>,
    custom: Vec<(Value, Vec<String>)>,
}

fn corpus() -> Corpus {
    let mut c = Corpus { exprs: Vec::new(), schemas: Vec::new(), custom: Vec::new() };
    for kind in ["schema", "parse", "eval"] {
        for entry in fs::read_dir(spec().join("conformance").join(kind)).unwrap() {
            let doc: Value = serde_json::from_str(&fs::read_to_string(entry.unwrap().path()).unwrap()).unwrap();
            if let Some(s) = doc.get("schema").and_then(Value::as_str) {
                c.schemas.push(s.to_owned());
            }
            let custom = doc.get("operators").and_then(|o| o.get("custom")).is_some();
            let mut texts = Vec::new();
            for case in doc["cases"].as_array().unwrap() {
                if let Some(s) = case.get("schema").and_then(Value::as_str) {
                    c.schemas.push(s.to_owned());
                }
                if let Some(e) = case.get("expression").and_then(Value::as_str) {
                    let e = expand(e);
                    if !e.starts_with("((((((((((") {
                        texts.push(e);
                    }
                }
            }
            if custom {
                c.custom.push((doc["operators"].clone(), texts));
            } else {
                c.exprs.extend(texts);
            }
        }
    }
    c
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
    "Or",
    "struct",
    "List",
    "is",
    "missing",
    "is missing",
    "is not missing",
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
    "1and",
    "10m",
    "-",
    "'a b'",
    "''",
    "'it''s'",
    "\u{e9}",
    "'\u{1f600}'",
    "'\u{7f}'",
    "'\u{85}'",
];
const CUSTOM_TOKENS: &[&str] = &[
    "~",
    "~~",
    "|",
    "||",
    "^",
    "^^",
    "precedes",
    "precedes(",
    "<",
    "<=",
    "<<",
    "!",
    "score",
    "name",
    "other",
    "ip",
    "(",
    ")",
    "1",
    "'x'",
    "and",
    "not",
    "is missing",
];
const SCHEMA_TOKENS: &[&str] = &[
    "a", "b", "Meta", "score", "Int", "Float", "Str", "Bool", "email", "List", "struct", "in", "IN", "Date", ":", "?",
    "|", "[", "]", "{", "}", "(", ")", ",", "->", "#", "# c", "\n", "\r\n", "\r", "min", "max", "pattern", "oneOf",
    "'x'", "\"x\"", "1", "-2", "0.5", "1x", "true", "[1, 2]", "  ", "\t",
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

fn check_agreement(label: &str, texts: &[String], oracle: &Oracle, ours: impl Fn(&str) -> bool) {
    let mut accepted = 0;
    let mut disagreements = Vec::new();
    for t in texts {
        let (o, h) = (oracle.accepts(t), ours(t));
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
    println!("{label}: {} texts agree ({accepted} well formed)", texts.len());
}

fn generated(rng: &mut Rng, seeds: &[String], tokens: &[&str], n: usize) -> Vec<String> {
    let mut out: Vec<String> = (0..n).map(|i| mutate(rng, &seeds[i % seeds.len()], tokens)).collect();
    out.extend((0..n).map(|_| soup(rng, tokens)));
    out
}

#[test]
fn expression_parser_agrees_with_rules_peg() {
    let oracle = Oracle::load("rules.peg", "expression");
    let set = operator_set(&[]);
    let ours = |t: &str| expr_matches(t, &set);
    let c = corpus();
    check_agreement("rules.peg corpus", &c.exprs, &oracle, ours);
    let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
    check_agreement("rules.peg generated", &generated(&mut rng, &c.exprs, EXPR_TOKENS, 50_000), &oracle, ours);
}

#[test]
fn derived_grammar_for_the_standard_set_is_rules_peg() {
    let base = peg_rules(&fs::read_to_string(spec().join("grammar/rules.peg")).unwrap());
    let derived = Oracle::from_rules(&derive(&base, Vec::new()), "expression");
    let original = Oracle::from_rules(&base, "expression");
    let c = corpus();
    let mut rng = Rng(0x0123_4567_89ab_cdef);
    check_agreement("derived standard grammar", &generated(&mut rng, &c.exprs, EXPR_TOKENS, 20_000), &derived, |t| {
        original.accepts(t)
    });
}

fn fixity(def: &Value) -> (Fixity, &'static str) {
    match (def["fixity"].as_str().unwrap(), def.get("associativity").and_then(Value::as_str)) {
        ("prefix", _) => (Fixity::Prefix, ""),
        (_, Some("left")) => (Fixity::InfixLeft, "left"),
        (_, Some("right")) => (Fixity::InfixRight, "right"),
        _ => (Fixity::InfixNone, "none"),
    }
}

#[test]
fn expression_parser_agrees_with_derived_grammars() {
    let base = peg_rules(&fs::read_to_string(spec().join("grammar/rules.peg")).unwrap());
    let c = corpus();
    assert!(!c.custom.is_empty(), "the corpus has a parse file with custom operators");
    for (i, (operators, texts)) in c.custom.iter().enumerate() {
        let defs: Vec<&Value> = operators["custom"].as_array().unwrap().iter().collect();
        let specs = defs
            .iter()
            .map(|d| OpSpec {
                token: d["token"].as_str().unwrap().into(),
                prefix: d["fixity"] == "prefix",
                binding_power: d["binding_power"].as_u64().unwrap() as u32,
                associativity: fixity(d).1,
                builtin: false,
            })
            .collect();
        let oracle = Oracle::from_rules(&derive(&base, specs), "expression");
        let set = operator_set(
            &defs
                .iter()
                .map(|d| OperatorDef {
                    token: d["token"].as_str().unwrap().into(),
                    fixity: fixity(d).0,
                    binding_power: d["binding_power"].as_u64().unwrap() as u32,
                    input_types: d["input_types"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .map(|t| t.as_str().unwrap().into())
                        .collect(),
                    result_type: d["result_type"].as_str().unwrap().into(),
                })
                .collect::<Vec<_>>(),
        );
        let ours = |t: &str| expr_matches(t, &set);
        check_agreement(&format!("derived grammar {i} corpus"), texts, &oracle, ours);
        let mut rng = Rng(0x5555_aaaa_1234_5678 + i as u64);
        let tokens: Vec<&str> = EXPR_TOKENS.iter().chain(CUSTOM_TOKENS).copied().collect();
        check_agreement(
            &format!("derived grammar {i} generated"),
            &generated(&mut rng, texts, &tokens, 30_000),
            &oracle,
            ours,
        );
    }
}

#[test]
fn schema_parser_agrees_with_schema_peg() {
    let oracle = Oracle::load("schema.peg", "schema");
    let c = corpus();
    check_agreement("schema.peg corpus", &c.schemas, &oracle, schema_matches);
    let mut rng = Rng(0x2545_f491_4f6c_dd1d);
    check_agreement(
        "schema.peg generated",
        &generated(&mut rng, &c.schemas, SCHEMA_TOKENS, 50_000),
        &oracle,
        schema_matches,
    );
}
