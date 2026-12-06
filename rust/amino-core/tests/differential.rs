//! Runs the generated differential inputs of rust/bench/gen_cases.py through amino-core itself, writing the JSON
//! lines rust/bench/diff_wasm.mjs and diff_py.py write, so that the bindings are compared with the core. Does
//! nothing unless `AMINO_DIFF_IN` and `AMINO_DIFF_OUT` name the input and output files.
//!
//! The inputs include expressions with unpaired surrogates, which a Rust string cannot hold, so the file is read
//! with the core's JSON reader, and such an expression gets the `syntax` error the bindings report for it.

#![cfg(all(feature = "json", feature = "regex"))]

use std::fs;

use amino_core::record::Json;
use amino_core::value::Value;
use amino_core::{Engine, Error, Outcome};
use serde_json::{Value as J, json};

const NOT_SCALAR: &str = "text contains a lone surrogate, which is not a Unicode scalar value";

fn error(e: &Error, text: &str) -> J {
    json!({"ok": false, "code": e.code.as_str(), "message": e.message, "offset": e.char_offset(text)})
}

fn canonical(o: &amino_core::Result<Outcome>) -> String {
    match o {
        Ok(Outcome::Value(Value::Bool(b))) => format!("b:{b}"),
        Ok(Outcome::Value(Value::Int(i))) => format!("i:{i}"),
        Ok(Outcome::Value(Value::Float(f))) => format!("f:{:016x}", f.to_bits()),
        Ok(Outcome::Value(Value::Str(s))) => format!("s:{s}"),
        Ok(Outcome::Value(_)) => unreachable!("no list or struct results"),
        Ok(Outcome::Unknown) => "unknown".into(),
        Ok(Outcome::Error(_)) => "error".into(),
        Err(_) => "rejected".into(),
    }
}

#[test]
fn differential_inputs() {
    let (Ok(input), Ok(output)) = (std::env::var("AMINO_DIFF_IN"), std::env::var("AMINO_DIFF_OUT")) else { return };
    let doc = Json::parse(&fs::read_to_string(input).unwrap()).unwrap();
    let field = |k: &str| doc.get(k).unwrap_or_else(|| panic!("{k}"));
    let Json::Str(schema) = field("schema") else { panic!("schema") };
    let engine = Engine::new(schema).unwrap();
    let mut lines = Vec::new();
    let Json::Array(expressions) = field("expressions") else { panic!("expressions") };
    for (i, text) in expressions.iter().enumerate() {
        let result = match text {
            Json::Str(text) => match engine.check(text) {
                Ok(c) => json!({"ok": true, "type": c.type_name}),
                Err(e) => error(&e, text),
            },
            _ => json!({"ok": false, "code": "syntax", "message": NOT_SCALAR, "offset": null}),
        };
        lines.push(json!({"file": "validate", "case": i, "result": result}));
    }
    let Json::Array(records) = field("records").clone() else { panic!("records") };
    let ids: Vec<i64> = records
        .iter()
        .map(|r| match r.get("id") {
            Some(Json::Number(n)) => n.exact.unwrap(),
            _ => panic!("id"),
        })
        .collect();
    let loaded = engine.load(&records);
    let reports: Vec<J> = loaded
        .reports()
        .iter()
        .map(|r| match r {
            Ok(w) => json!({"ok": true, "warnings": w}),
            Err(e) => json!({"ok": false, "code": e.code.as_str(), "message": e.message}),
        })
        .collect();
    lines.push(json!({"file": "reports", "case": 0, "result": reports}));
    let Json::Array(eval_expressions) = field("eval_expressions") else { panic!("eval_expressions") };
    for (i, text) in eval_expressions.iter().enumerate() {
        let Json::Str(text) = text else { panic!("eval expression") };
        let rule = match engine.compile(text) {
            Ok(rule) => rule,
            Err(e) => {
                lines.push(json!({"file": "filter", "case": i, "result": error(&e, text)}));
                continue;
            }
        };
        let pick = |flags: Vec<bool>| ids.iter().zip(flags).filter(|(_, m)| *m).map(|(id, _)| *id).collect::<Vec<_>>();
        let result = match (rule.filter(&records), rule.filter_loaded(&loaded)) {
            (Ok(f), Ok(l)) => json!({"ok": true, "matches": pick(f), "matchesLoaded": pick(l)}),
            (Err(e), _) | (_, Err(e)) => error(&e, ""),
        };
        lines.push(json!({"file": "filter", "case": i, "result": result}));
        let outcomes: Vec<String> = rule.outcomes(&records).iter().map(canonical).collect();
        let loaded_outcomes: Vec<String> = rule.outcomes_loaded(&loaded).unwrap().iter().map(canonical).collect();
        lines.push(
            json!({"file": "outcomes", "case": i, "result": {"outcomes": outcomes, "loadedOutcomes": loaded_outcomes}}),
        );
    }
    let text: String = lines.iter().map(|l| format!("{l}\n")).collect();
    fs::write(output, text).unwrap();
}
