//! Runs every case in spec/conformance against amino-core and prints the pass count per file.
//!
//! The corpus has no `rust` entries in its `xfail` maps, so every case must pass. Set `AMINO_RESULTS_OUT` to a
//! path to also write each case's outcome as JSON lines, in the format the WebAssembly and Python wrappers write,
//! so the three can be compared.

#![cfg(all(feature = "json", feature = "regex"))]

use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};

use amino_core::record::Json;
use amino_core::{Engine, Error, Preset};
use serde_json::{Value, json};

fn corpus() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../spec/conformance")
}

fn files(kind: &str) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = fs::read_dir(corpus().join(kind))
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "json"))
        .collect();
    out.sort();
    out
}

/// Expands the `@deep:N` and `@long:N` macros of spec/conformance/README.md.
pub fn expand(expr: &str) -> String {
    if let Some(n) = expr.strip_prefix("@deep:") {
        let n: usize = n.parse().unwrap();
        return format!("{}score > 1{}", "(".repeat(n), ")".repeat(n));
    }
    if let Some(n) = expr.strip_prefix("@long:") {
        let n: usize = n.parse().unwrap();
        return format!("score > 1{}", " ".repeat(n - "score > 1".len()));
    }
    expr.to_owned()
}

fn error_json(e: &Error, text: &str) -> Value {
    json!({"ok": false, "code": e.code.as_str(), "message": e.message, "offset": e.char_offset(text)})
}

fn engine_for(doc: &Value) -> Result<Engine, Error> {
    let preset = match doc.get("operators").and_then(Value::as_str) {
        Some(name) => Preset::named(name)?,
        None => Preset::standard(),
    };
    Engine::builder(doc["schema"].as_str().unwrap()).preset(preset).build()
}

struct Outcome {
    file: String,
    case: String,
    result: Value,
    pass: bool,
    expected: String,
}

fn rel(path: &Path) -> String {
    let p = path.strip_prefix(corpus()).unwrap();
    p.to_string_lossy().into_owned()
}

fn run_schema(path: &Path, out: &mut Vec<Outcome>) {
    let doc: Value = serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap();
    for case in doc["cases"].as_array().unwrap() {
        let text = case["schema"].as_str().unwrap();
        let result = match Engine::new(text) {
            Ok(_) => json!({"ok": true}),
            Err(e) => error_json(&e, text),
        };
        let pass = if case["expect"] == "accept" {
            result["ok"] == true
        } else {
            result["ok"] == false && result["code"] == case["error"]
        };
        let expected =
            if case["expect"] == "accept" { "accept".to_owned() } else { format!("reject {}", case["error"]) };
        out.push(Outcome { file: rel(path), case: case["name"].as_str().unwrap().to_owned(), result, pass, expected });
    }
}

fn run_parse(path: &Path, out: &mut Vec<Outcome>) {
    let doc: Value = serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap();
    let engine = engine_for(&doc).expect("parse file schema loads");
    for case in doc["cases"].as_array().unwrap() {
        let text = expand(case["expression"].as_str().unwrap());
        let result = match engine.check(&text) {
            Ok(c) => json!({"ok": true, "type": c.type_name}),
            Err(e) => error_json(&e, &text),
        };
        let pass = if case["expect"] == "accept" {
            result["ok"] == true && result["type"] == case["type"]
        } else {
            result["ok"] == false && result["code"] == case["error"]
        };
        let expected = if case["expect"] == "accept" {
            format!("accept {}", case["type"])
        } else {
            format!("reject {}", case["error"])
        };
        out.push(Outcome { file: rel(path), case: case["name"].as_str().unwrap().to_owned(), result, pass, expected });
    }
}

fn run_eval(path: &Path, out: &mut Vec<Outcome>) {
    let doc: Value = serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap();
    let engine = engine_for(&doc).expect("eval file schema loads");
    let records: Vec<Json> = doc["records"].as_array().unwrap().iter().map(Json::from).collect();
    let ids: Vec<i64> = doc["records"].as_array().unwrap().iter().map(|r| r["id"].as_i64().unwrap()).collect();
    for case in doc["cases"].as_array().unwrap() {
        let text = case["expression"].as_str().unwrap();
        let result = match engine.compile(text) {
            Ok(rule) => {
                let flags = rule.filter(&records);
                let mut matched: Vec<i64> = ids.iter().zip(flags).filter(|(_, m)| *m).map(|(id, _)| *id).collect();
                matched.sort_unstable();
                json!({"ok": true, "matches": matched})
            }
            Err(e) => error_json(&e, text),
        };
        let pass = result["ok"] == true && result["matches"] == case["matches"];
        out.push(Outcome {
            file: rel(path),
            case: text.to_owned(),
            result,
            pass,
            expected: format!("matches {}", case["matches"]),
        });
    }
}

#[test]
fn conformance_corpus() {
    let mut outcomes = Vec::new();
    for p in files("schema") {
        run_schema(&p, &mut outcomes);
    }
    for p in files("parse") {
        run_parse(&p, &mut outcomes);
    }
    for p in files("eval") {
        run_eval(&p, &mut outcomes);
    }

    let mut report = String::new();
    let mut files_seen: Vec<String> = outcomes.iter().map(|o| o.file.clone()).collect();
    files_seen.dedup();
    let mut total = (0, 0);
    for f in &files_seen {
        let cases: Vec<&Outcome> = outcomes.iter().filter(|o| &o.file == f).collect();
        let passed = cases.iter().filter(|o| o.pass).count();
        total.0 += passed;
        total.1 += cases.len();
        writeln!(report, "{f:32} {passed:>3}/{:<3}", cases.len()).unwrap();
    }
    writeln!(report, "{:32} {:>3}/{:<3}", "total", total.0, total.1).unwrap();
    let failures: Vec<&Outcome> = outcomes.iter().filter(|o| !o.pass).collect();
    for o in &failures {
        writeln!(report, "FAIL {} :: {} — expected {}, got {}", o.file, o.case, o.expected, o.result).unwrap();
    }
    println!("{report}");

    if let Ok(path) = std::env::var("AMINO_RESULTS_OUT") {
        let mut lines = String::new();
        for o in &outcomes {
            lines.push_str(&json!({"file": o.file, "case": o.case, "result": o.result}).to_string());
            lines.push('\n');
        }
        fs::write(path, lines).unwrap();
    }

    assert!(failures.is_empty(), "{} conformance failures:\n{report}", failures.len());
}
