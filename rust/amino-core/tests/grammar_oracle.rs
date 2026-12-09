//! Compares the hand-written parsers with the normative grammars.
//!
//! The test reads spec/grammar/rules.peg and spec/grammar/schema.peg, translates them mechanically into pest
//! syntax, and runs them on pest's grammar VM. On every corpus text and on many generated ones (corpus texts with
//! random edits, and random token sequences), the parser must accept exactly the texts the grammar accepts, and for
//! an expression it accepts, build the same tree: the same operators applied to the same operands, grouped the same
//! way. For the corpus file that declares custom operators, and for randomly drawn operator sets, the test derives
//! the grammar from rules.peg by the construction of SPEC.md §6.5, written here from the spec independently of the
//! parser, and compares the parser with that.
//!
//! This is differential testing, strong evidence rather than proof. Corpus texts the PEG library cannot read as
//! given, those carried as `expression_text` because they are not Unicode scalar values, are listed and left to
//! tests/conformance.rs. Texts nested hundreds deep are included, on a thread with a large stack.

use std::fs;
use std::path::{Path, PathBuf};

use amino_core::expr::ops::{Fixity, OperatorDef, OperatorSet, check_registration, operator_set};
use amino_core::expr::parse::{Kind, Node, parse_for_tests};
use amino_core::schema::parse::matches_grammar as schema_matches;
use pest::iterators::Pair;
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

/// A symbol token is made of characters from the alphabet of SPEC.md §6.5; `_` and `_1` are names.
fn is_symbol(t: &str) -> bool {
    !t.is_empty() && t.chars().all(|c| "!#&;<=>\\^|~".contains(c))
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

    /// The normalized tree of an expression text the grammar accepts.
    fn tree(&self, text: &str) -> Option<String> {
        let mut pairs = self.vm.parse(&self.start, text).ok()?;
        Some(pest_tree(pairs.next().expect("the start rule")))
    }
}

fn squeeze(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn is_op_rule(rule: &str) -> bool {
    matches!(rule, "p_OR" | "p_AND" | "p_NOT" | "p_cmp_op" | "p_presence") || rule.starts_with("p_op_")
}

fn meaningful<'i>(pair: Pair<'i, &'i str>) -> Vec<Pair<'i, &'i str>> {
    pair.into_inner().filter(|p| !matches!(p.as_rule(), "p_s" | "p_S" | "p_eof")).collect()
}

/// Folds `a op b op c …` from the left; a right-associative level nests in the grammar's own parse.
fn fold(items: Vec<String>) -> String {
    let mut it = items.into_iter();
    let mut acc = it.next().expect("an operand");
    while let Some(op) = it.next() {
        match it.next() {
            Some(right) => acc = format!("({acc} {op} {right})"),
            None => acc = format!("({acc} {op})"),
        }
    }
    acc
}

/// The tree of a pest parse, written as nested applications.
fn pest_tree(pair: Pair<'_, &str>) -> String {
    match pair.as_rule() {
        "p_literal" | "p_field" => pair.as_str().to_owned(),
        "p_call" => {
            let children = meaningful(pair);
            let name = children[0].as_str().to_owned();
            let args: Vec<String> = children
                .into_iter()
                .filter(|c| c.as_rule() == "p_arguments")
                .flat_map(|a| meaningful(a).into_iter().map(pest_tree).collect::<Vec<_>>())
                .collect();
            format!("{name}({})", args.join(", "))
        }
        rule if is_op_rule(rule) => squeeze(pair.as_str()),
        _ => {
            let children = meaningful(pair);
            if children.len() == 1 {
                return pest_tree(children.into_iter().next().unwrap());
            }
            if is_op_rule(children[0].as_rule()) {
                let mut it = children.into_iter();
                let op = squeeze(it.next().unwrap().as_str());
                let rest: Vec<String> = it.map(pest_tree).collect();
                return format!("({op} {})", rest.join(" "));
            }
            fold(children.into_iter().map(pest_tree).collect())
        }
    }
}

/// The tree the hand-written parser built, written the same way.
fn node_tree(text: &str, set: &OperatorSet, n: &Node) -> String {
    let tok = |t: &usize| set.entries[*t].text.clone();
    match &n.kind {
        Kind::Lit(_) => text[n.start..n.end].to_owned(),
        Kind::Field(path) => path.join("."),
        Kind::Call(name, args) => {
            format!("{name}({})", args.iter().map(|a| node_tree(text, set, a)).collect::<Vec<_>>().join(", "))
        }
        Kind::Prefix(t, x) => format!("({} {})", tok(t), node_tree(text, set, x)),
        Kind::Infix(t, l, r) => format!("({} {} {})", node_tree(text, set, l), tok(t), node_tree(text, set, r)),
        Kind::Presence { negated, operand } => {
            format!("({} is {}missing)", node_tree(text, set, operand), if *negated { "not " } else { "" })
        }
        Kind::Chain { tokens, operands, right: false } => {
            let mut acc = node_tree(text, set, &operands[0]);
            for (t, o) in tokens.iter().zip(&operands[1..]) {
                acc = format!("({acc} {} {})", tok(t), node_tree(text, set, o));
            }
            acc
        }
        Kind::Chain { tokens, operands, right: true } => {
            let mut acc = node_tree(text, set, operands.last().unwrap());
            for (t, o) in tokens.iter().zip(operands).rev() {
                acc = format!("({} {} {acc})", node_tree(text, set, o), tok(t));
            }
            acc
        }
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
    not_text: Vec<String>,
}

fn corpus() -> Corpus {
    let mut c = Corpus { exprs: Vec::new(), schemas: Vec::new(), custom: Vec::new(), not_text: Vec::new() };
    let mut paths: Vec<PathBuf> = ["schema", "parse", "eval"]
        .iter()
        .flat_map(|k| fs::read_dir(spec().join("conformance").join(k)).unwrap().map(|e| e.unwrap().path()))
        .collect();
    paths.sort();
    for path in paths {
        let doc: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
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
                texts.push(expand(e));
            } else if case.get("expression_text").is_some() {
                c.not_text.push(format!("{} :: {}", path.file_name().unwrap().to_string_lossy(), case["name"]));
            }
        }
        if custom {
            c.custom.push((doc["operators"].clone(), texts));
        } else {
            c.exprs.extend(texts);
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
    "&",
    "<=>",
    "#",
    ";",
    "\\",
    "precedes",
    "precedes(",
    "near",
    "xor",
    "_",
    "_1",
    "_(",
    "_x",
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
    let n = 1 + rng.below(12);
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

fn generated(rng: &mut Rng, seeds: &[String], tokens: &[&str], n: usize) -> Vec<String> {
    let mut out: Vec<String> = (0..n).map(|i| mutate(rng, &seeds[i % seeds.len()], tokens)).collect();
    out.extend((0..n).map(|_| soup(rng, tokens)));
    out
}

/// Runs a test body on a thread with a stack large enough for the deepest corpus texts in both parsers.
fn on_big_stack(f: impl FnOnce() + Send + 'static) {
    std::thread::Builder::new().stack_size(1 << 30).spawn(f).unwrap().join().unwrap();
}

/// Requires the parser and the grammar to accept the same texts, with the same trees.
fn compare_expressions(label: &str, texts: &[String], oracle: &Oracle, set: &OperatorSet) {
    let mut accepted = 0;
    let mut disagreements = Vec::new();
    for t in texts {
        let ours = parse_for_tests(t, set, usize::MAX).map(|n| node_tree(t, set, &n));
        let theirs = oracle.tree(t);
        accepted += usize::from(theirs.is_some());
        if ours != theirs {
            disagreements.push(format!("{t:?}:\n  grammar {theirs:?}\n  parser  {ours:?}"));
        }
    }
    assert!(
        disagreements.is_empty(),
        "{label}: {} disagreements, first:\n{}",
        disagreements.len(),
        disagreements[..disagreements.len().min(8)].join("\n")
    );
    println!("{label}: {} texts agree, trees included ({accepted} well formed)", texts.len());
}

#[test]
fn expression_parser_agrees_with_rules_peg() {
    on_big_stack(|| {
        let oracle = Oracle::load("rules.peg", "expression");
        let set = operator_set(&[]);
        let c = corpus();
        assert_eq!(c.not_text.len(), 2, "corpus cases left to tests/conformance.rs: {:?}", c.not_text);
        println!("left to tests/conformance.rs, not Unicode scalar values: {:?}", c.not_text);
        compare_expressions("rules.peg corpus", &c.exprs, &oracle, &set);
        let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
        compare_expressions("rules.peg generated", &generated(&mut rng, &c.exprs, EXPR_TOKENS, 50_000), &oracle, &set);
    });
}

#[test]
fn derived_grammar_for_the_standard_set_is_rules_peg() {
    on_big_stack(|| {
        let base = peg_rules(&fs::read_to_string(spec().join("grammar/rules.peg")).unwrap());
        let derived = Oracle::from_rules(&derive(&base, Vec::new()), "expression");
        let original = Oracle::from_rules(&base, "expression");
        let c = corpus();
        let mut rng = Rng(0x0123_4567_89ab_cdef);
        let mut texts = c.exprs.clone();
        texts.extend(generated(&mut rng, &c.exprs, EXPR_TOKENS, 20_000));
        for t in &texts {
            assert_eq!(derived.tree(t), original.tree(t), "{t:?}");
        }
        println!("derived standard grammar: {} texts give the same trees as rules.peg", texts.len());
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

fn assoc_name(f: Fixity) -> &'static str {
    match f {
        Fixity::Prefix => "",
        Fixity::InfixLeft => "left",
        Fixity::InfixRight => "right",
        Fixity::InfixNone => "none",
    }
}

fn spec_of(d: &OperatorDef) -> OpSpec {
    OpSpec {
        token: d.token.clone(),
        prefix: d.fixity == Fixity::Prefix,
        binding_power: d.binding_power,
        associativity: assoc_name(d.fixity),
        builtin: false,
    }
}

fn compare_operator_set(label: &str, defs: &[OperatorDef], seeds: &[String], rng: &mut Rng, n: usize) {
    let base = peg_rules(&fs::read_to_string(spec().join("grammar/rules.peg")).unwrap());
    let oracle = Oracle::from_rules(&derive(&base, defs.iter().map(spec_of).collect()), "expression");
    let set = operator_set(defs);
    let mut tokens: Vec<&str> = EXPR_TOKENS.iter().chain(CUSTOM_TOKENS).copied().collect();
    tokens.extend(defs.iter().map(|d| d.token.as_str()));
    compare_expressions(&format!("{label} corpus"), seeds, &oracle, &set);
    compare_expressions(&format!("{label} generated"), &generated(rng, seeds, &tokens, n), &oracle, &set);
}

#[test]
fn expression_parser_agrees_with_derived_grammars() {
    on_big_stack(|| {
        let c = corpus();
        assert!(!c.custom.is_empty(), "the corpus has a parse file with custom operators");
        for (i, (operators, texts)) in c.custom.iter().enumerate() {
            let defs: Vec<OperatorDef> = operators["custom"]
                .as_array()
                .unwrap()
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
                .collect();
            let mut rng = Rng(0x5555_aaaa_1234_5678 + i as u64);
            compare_operator_set(&format!("corpus operator set {i}"), &defs, texts, &mut rng, 30_000);
        }
    });
}

const RANDOM_TOKENS: &[&str] = &[
    "~", "~~", "|", "||", "^", "&", "<=>", "!", "#", ";", "\\", "near", "_", "_1", "xor", "precedes", "<", "in",
    "contains", "and", "or", "not",
];
const RANDOM_POWERS: &[u32] = &[5, 10, 15, 20, 25, 30, 35, 40, 45, 50, 60, 70];

#[test]
fn expression_parser_agrees_with_randomly_drawn_operator_sets() {
    on_big_stack(|| {
        let c = corpus();
        let mut rng = Rng(0xdead_beef_cafe_f00d);
        let mut sets = 0;
        while sets < 40 {
            let mut defs: Vec<OperatorDef> = Vec::new();
            for _ in 0..1 + rng.below(5) {
                let token = rng.pick(RANDOM_TOKENS).to_owned();
                let fixity = [Fixity::Prefix, Fixity::InfixLeft, Fixity::InfixRight, Fixity::InfixNone][rng.below(4)];
                let binding_power = RANDOM_POWERS[rng.below(RANDOM_POWERS.len())];
                let arity = if fixity == Fixity::Prefix { 1 } else { 2 };
                let ty = ["Int", "Str", "Bool"][rng.below(3)];
                let def = OperatorDef {
                    token,
                    fixity,
                    binding_power,
                    input_types: vec![ty.to_owned(); arity],
                    result_type: ty.into(),
                };
                if check_registration(&def, &defs).is_ok() {
                    defs.push(def);
                }
            }
            if defs.is_empty() {
                continue;
            }
            let summary: Vec<String> =
                defs.iter().map(|d| format!("{} {:?} {}", d.token, d.fixity, d.binding_power)).collect();
            compare_operator_set(
                &format!("random set {sets} [{}]", summary.join("; ")),
                &defs,
                &c.exprs,
                &mut rng,
                2_000,
            );
            sets += 1;
        }
    });
}

#[test]
fn schema_parser_agrees_with_schema_peg() {
    on_big_stack(|| {
        let oracle = Oracle::load("schema.peg", "schema");
        let c = corpus();
        let check = |label: &str, texts: &[String]| {
            let mut accepted = 0;
            for t in texts {
                let theirs = oracle.accepts(t);
                accepted += usize::from(theirs);
                assert_eq!(schema_matches(t), theirs, "{label}: {t:?}");
            }
            println!("{label}: {} texts agree ({accepted} well formed)", texts.len());
        };
        check("schema.peg corpus", &c.schemas);
        let mut rng = Rng(0x2545_f491_4f6c_dd1d);
        check("schema.peg generated", &generated(&mut rng, &c.schemas, SCHEMA_TOKENS, 50_000));
    });
}
