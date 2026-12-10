//! Runs every case in spec/conformance against amino-core and prints the pass count per file.
//!
//! Every case must pass, except those whose `xfail` map names `rust`. Eval cases check the full outcome of each
//! record (true, false, unknown, or error), since amino-core reports outcomes (SPEC.md §9.7). Set
//! `AMINO_RESULTS_OUT` to a path to also write each case's result as JSON lines, in the format the WebAssembly and
//! Python wrappers write, so the three can be compared.

#![cfg(all(feature = "json", feature = "regex"))]

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use amino_core::eval::FunctionImpl;
use amino_core::record::Json;
use amino_core::types::{Prim, Validator};
use amino_core::value::Value;
use amino_core::{Engine, EngineBuilder, Error, Fixity, OperatorDef, Outcome, Preset};
use serde_json::{Value as J, json};

const HOST: &str = "rust";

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

fn load(path: &Path) -> J {
    serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap()
}

/// Expands the macros of spec/conformance/README.md.
pub fn expand(expr: &str) -> String {
    let parts: Vec<&str> = expr.splitn(3, ':').collect();
    let n = |s: &str| s.parse::<usize>().unwrap();
    match parts.as_slice() {
        ["@deep", count] => format!("{}score > 1{}", "(".repeat(n(count)), ")".repeat(n(count))),
        ["@deep", count, text] => format!("{}{text}{}", "(".repeat(n(count)), ")".repeat(n(count))),
        ["@open", count, text] => format!("{}{text}", "(".repeat(n(count))),
        ["@long", count] => format!("score > 1{}", " ".repeat(n(count) - "score > 1".len())),
        ["@long", count, text] => format!("score > 1{}{text}", " ".repeat(n(count) - "score > 1".len() - text.len())),
        _ => expr.to_owned(),
    }
}

fn hex_bytes(hex: &str) -> Vec<u8> {
    (0..hex.len()).step_by(2).map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap()).collect()
}

fn error_json(e: &Error, offset: Option<usize>) -> J {
    json!({"ok": false, "code": e.code.as_str(), "message": e.message, "offset": offset})
}

fn fixity(def: &J) -> Fixity {
    match (def["fixity"].as_str().unwrap(), def.get("associativity").and_then(J::as_str)) {
        ("prefix", _) => Fixity::Prefix,
        (_, Some("left")) => Fixity::InfixLeft,
        (_, Some("right")) => Fixity::InfixRight,
        _ => Fixity::InfixNone,
    }
}

/// Registers a file's custom types and their corpus test validators (spec/conformance/README.md).
fn with_types(mut b: EngineBuilder, doc: &J) -> Result<EngineBuilder, Error> {
    for t in doc.get("types").and_then(J::as_array).into_iter().flatten() {
        let validator: Validator = match t["validator"].as_str().unwrap() {
            "accept" => Arc::new(|_: &Value| true),
            "true_only" => Arc::new(|v: &Value| matches!(v, Value::Bool(true))),
            other => panic!("unknown test validator {other}"),
        };
        let base = Prim::from_name(t["base"].as_str().unwrap()).expect("a base type");
        b = b.custom_type(t["name"].as_str().unwrap(), base, validator)?;
    }
    Ok(b)
}

fn builder(doc: &J) -> Result<EngineBuilder, Error> {
    let mut b = with_types(Engine::builder(doc["schema"].as_str().unwrap()), doc)?;
    match doc.get("operators") {
        None => {}
        Some(J::String(name)) => b = b.preset(Preset::named(name)?),
        Some(J::Array(tokens)) => {
            b = b.preset(Preset::list(&tokens.iter().map(|t| t.as_str().unwrap()).collect::<Vec<_>>())?)
        }
        Some(J::Object(o)) => {
            b = b.preset(Preset::named(o["preset"].as_str().unwrap_or("standard"))?);
            for def in o.get("custom").and_then(J::as_array).into_iter().flatten() {
                b = b.operator(OperatorDef {
                    token: def["token"].as_str().unwrap().to_owned(),
                    fixity: fixity(def),
                    binding_power: def["binding_power"].as_u64().unwrap() as u32,
                    input_types: def["input_types"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .map(|t| t.as_str().unwrap().into())
                        .collect(),
                    result_type: def["result_type"].as_str().unwrap().to_owned(),
                })?;
            }
        }
        Some(other) => panic!("unknown operators field {other}"),
    }
    if let Some(J::Object(fns)) = doc.get("functions") {
        for (name, kind) in fns {
            let f: FunctionImpl = match kind.as_str().unwrap() {
                "fail" => Arc::new(|_| Err("the test function fails on every call".into())),
                "is_null" => Arc::new(|args| Ok(Some(Value::Bool(args[0].is_none())))),
                "is_negative_zero" => Arc::new(|args| {
                    Ok(Some(Value::Bool(matches!(args[0], Some(Value::Float(f)) if f == 0.0 && f.is_sign_negative()))))
                }),
                "negative_zero" => Arc::new(|_| Ok(Some(Value::Float(-0.0)))),
                other => panic!("unknown test function {other}"),
            };
            b = b.function(name, f);
        }
    }
    Ok(b)
}

pub struct Outcome2 {
    pub file: String,
    pub case: String,
    pub result: J,
    pub pass: bool,
    pub expected: String,
    pub xfail: Option<String>,
}

fn rel(path: &Path) -> String {
    path.strip_prefix(corpus()).unwrap().to_string_lossy().into_owned()
}

fn xfail(case: &J) -> Option<String> {
    case.get("xfail").and_then(|x| x.get(HOST)).and_then(J::as_str).map(str::to_owned)
}

fn run_schema(path: &Path, out: &mut Vec<Outcome2>) {
    let doc = load(path);
    for case in doc["cases"].as_array().unwrap() {
        let text = case["schema"].as_str().unwrap();
        let result = match Engine::new(text) {
            Ok(_) => json!({"ok": true}),
            Err(e) => error_json(&e, e.char_offset(text)),
        };
        let pass = if case["expect"] == "accept" {
            result["ok"] == true
        } else {
            result["ok"] == false && result["code"] == case["error"]
        };
        let expected =
            if case["expect"] == "accept" { "accept".to_owned() } else { format!("reject {}", case["error"]) };
        out.push(Outcome2 {
            file: rel(path),
            case: case["name"].as_str().unwrap().to_owned(),
            result,
            pass,
            expected,
            xfail: xfail(case),
        });
    }
}

fn run_parse(path: &Path, out: &mut Vec<Outcome2>) {
    run_parse_doc(path, &load(path), out);
}

fn run_parse_doc(path: &Path, doc: &J, out: &mut Vec<Outcome2>) {
    let doc = doc.clone();
    let engine = builder(&doc).and_then(EngineBuilder::build).expect("parse file schema loads");
    for case in doc["cases"].as_array().unwrap() {
        let result = if let Some(text) = case.get("expression").and_then(J::as_str) {
            let text = expand(text);
            match engine.check(&text) {
                Ok(c) => json!({"ok": true, "type": c.type_name}),
                Err(e) => error_json(&e, e.char_offset(&text)),
            }
        } else {
            let bytes = hex_bytes(case["expression_text"]["utf8"].as_str().unwrap());
            match engine.check_bytes(&bytes) {
                Ok(c) => json!({"ok": true, "type": c.type_name}),
                Err(e) => error_json(&e, None),
            }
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
        out.push(Outcome2 {
            file: rel(path),
            case: case["name"].as_str().unwrap().to_owned(),
            result,
            pass,
            expected,
            xfail: xfail(case),
        });
    }
}

fn records(doc: &J) -> (Vec<Json>, Vec<i64>) {
    let Json::Array(mut raw) = Json::parse(&doc["records"].to_string()).unwrap() else { panic!("records") };
    let ids: Vec<i64> = doc["records"].as_array().unwrap().iter().map(|r| r["id"].as_i64().unwrap()).collect();
    for entry in doc.get("record_text").and_then(J::as_array).into_iter().flatten() {
        let at = ids.iter().position(|&id| id == entry["id"].as_i64().unwrap()).unwrap();
        let value = match String::from_utf8(hex_bytes(entry["utf8"].as_str().unwrap())) {
            Ok(s) => Json::Str(s),
            Err(_) => Json::NotScalar,
        };
        if let Json::Object(fields) = &mut raw[at] {
            let field = entry["field"].as_str().unwrap();
            fields.retain(|(k, _)| k != field);
            fields.push((field.to_owned(), value));
        }
    }
    (raw, ids)
}

fn ids_of(case: &J, key: &str) -> Vec<i64> {
    let mut v: Vec<i64> =
        case.get(key).and_then(J::as_array).into_iter().flatten().map(|x| x.as_i64().unwrap()).collect();
    v.sort_unstable();
    v
}

fn run_eval(path: &Path, out: &mut Vec<Outcome2>) {
    run_eval_doc(path, &load(path), out);
}

fn run_eval_doc(path: &Path, doc: &J, out: &mut Vec<Outcome2>) {
    let doc = doc.clone();
    let engine = builder(&doc).and_then(EngineBuilder::build).expect("eval file schema loads");
    let (recs, ids) = records(&doc);
    for case in doc["cases"].as_array().unwrap() {
        let text = case["expression"].as_str().unwrap();
        let result = match engine.compile(text).and_then(|rule| {
            rule.filter(&recs)?;
            Ok(rule)
        }) {
            Ok(rule) => {
                let mut classes: BTreeMap<&str, Vec<i64>> = BTreeMap::new();
                for (id, o) in ids.iter().zip(rule.outcomes(&recs)) {
                    let class = match o {
                        Ok(o) if o.is_true() => "matches",
                        Ok(Outcome::Unknown) => "unknown",
                        Ok(Outcome::Error(_)) => "error",
                        _ => "false",
                    };
                    classes.entry(class).or_default().push(*id);
                }
                let get = |k: &str| classes.get(k).cloned().unwrap_or_default();
                json!({"ok": true, "matches": get("matches"), "unknown": get("unknown"), "error": get("error")})
            }
            Err(e) => error_json(&e, e.char_offset(text)),
        };
        let (pass, expected) = match case.get("reject").and_then(J::as_str) {
            Some(code) => (result["ok"] == false && result["code"] == code, format!("reject {code}")),
            None => {
                let want = json!({"matches": ids_of(case, "matches"), "unknown": ids_of(case, "unknown"), "error": ids_of(case, "error")});
                let got = json!({"matches": result["matches"], "unknown": result["unknown"], "error": result["error"]});
                (result["ok"] == true && want == got, want.to_string())
            }
        };
        out.push(Outcome2 { file: rel(path), case: text.to_owned(), result, pass, expected, xfail: xfail(case) });
    }
}

/// SPEC.md §5.10, as the corpus README checks it: every schema the corpus accepts exports to text that loads, with
/// the same custom types, into an engine whose export is the same text, and every parse and eval case gives its
/// expected result against the engine loaded from the export.
#[test]
fn exports_round_trip() {
    let mut checked = 0;
    let mut export = |text: &str, doc: &J| -> Option<String> {
        let first = with_types(Engine::builder(text), doc).and_then(EngineBuilder::build).ok()?;
        let exported = first.schema().export();
        let again = with_types(Engine::builder(&exported), doc)
            .and_then(EngineBuilder::build)
            .unwrap_or_else(|e| panic!("the export of {text:?} does not load: {e}\n{exported}"));
        assert_eq!(again.schema().export(), exported, "the export of {text:?} does not round-trip");
        checked += 1;
        Some(exported)
    };
    for p in files("schema") {
        for case in load(&p)["cases"].as_array().unwrap() {
            export(case["schema"].as_str().unwrap(), &J::Null);
        }
    }
    let mut outcomes = Vec::new();
    for (kind, run) in [("parse", run_parse_doc as fn(&Path, &J, &mut Vec<Outcome2>)), ("eval", run_eval_doc)] {
        for p in files(kind) {
            let mut doc = load(&p);
            let exported = export(doc["schema"].as_str().unwrap(), &doc).expect("a parse or eval file's schema loads");
            doc["schema"] = J::String(exported);
            run(&p, &doc, &mut outcomes);
        }
    }
    let failed: Vec<String> = outcomes
        .iter()
        .filter(|o| !o.pass && o.xfail.is_none())
        .map(|o| format!("{} :: {}: expected {}, got {}", o.file, o.case, o.expected, o.result))
        .collect();
    assert!(failed.is_empty(), "against the exported schema:\n{}", failed.join("\n"));
    assert!(checked > 50 && outcomes.len() > 250, "only {checked} schemas and {} cases checked", outcomes.len());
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
        let cases: Vec<&Outcome2> = outcomes.iter().filter(|o| &o.file == f).collect();
        let passed = cases.iter().filter(|o| o.pass).count();
        total.0 += passed;
        total.1 += cases.len();
        writeln!(report, "{f:32} {passed:>3}/{:<3}", cases.len()).unwrap();
    }
    writeln!(report, "{:32} {:>3}/{:<3}", "total", total.0, total.1).unwrap();
    let mut unexpected = 0;
    for o in &outcomes {
        match (&o.xfail, o.pass) {
            (None, false) => {
                unexpected += 1;
                writeln!(report, "FAIL {} :: {} — expected {}, got {}", o.file, o.case, o.expected, o.result).unwrap();
            }
            (Some(reason), true) => {
                unexpected += 1;
                writeln!(report, "XPASS {} :: {} — remove the xfail: {reason}", o.file, o.case).unwrap();
            }
            (Some(reason), false) => writeln!(report, "xfail {} :: {} — {reason}", o.file, o.case).unwrap(),
            (None, true) => {}
        }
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

    assert_eq!(unexpected, 0, "conformance failures:\n{report}");
}

/// Writes a value in the binary form `amino_core::wire` reads.
fn wire_value(j: &Json, out: &mut Vec<u8>) {
    let bytes = |b: &[u8], out: &mut Vec<u8>| {
        out.extend_from_slice(&(b.len() as u32).to_le_bytes());
        out.extend_from_slice(b);
    };
    match j {
        Json::Null => out.push(0),
        Json::Bool(b) => out.push(1 + u8::from(*b)),
        Json::Number(n) => match n.exact {
            Some(i) => {
                out.push(3);
                out.extend_from_slice(&i.to_le_bytes());
            }
            None => {
                out.push(4);
                out.extend_from_slice(&n.float.to_bits().to_le_bytes());
            }
        },
        Json::Str(s) => {
            out.push(5);
            bytes(s.as_bytes(), out);
        }
        Json::NotScalar => {
            out.push(5);
            bytes(&[0xff], out);
        }
        Json::Opaque => out.push(8),
        Json::Array(items) => {
            out.push(6);
            out.extend_from_slice(&(items.len() as u32).to_le_bytes());
            for it in items {
                wire_value(it, out);
            }
        }
        Json::Object(entries) => {
            out.push(7);
            out.extend_from_slice(&(entries.len() as u32).to_le_bytes());
            for (k, v) in entries {
                bytes(k.as_bytes(), out);
                wire_value(v, out);
            }
        }
    }
}

/// Writes records as the npm package does: an object as its top-level fields by position, anything else as a value.
fn wire_records(engine: &Engine, records: &[Json]) -> Vec<u8> {
    let names: Vec<&str> = engine.schema().fields.iter().map(|f| f.name.as_str()).collect();
    let mut out = (records.len() as u32).to_le_bytes().to_vec();
    for r in records {
        match r {
            Json::Object(entries) => {
                let declared: Vec<(usize, &Json)> =
                    entries.iter().filter_map(|(k, v)| names.iter().position(|n| n == k).map(|i| (i, v))).collect();
                out.push(10);
                out.extend_from_slice(&(declared.len() as u32).to_le_bytes());
                for (i, v) in declared {
                    out.extend_from_slice(&(i as u32).to_le_bytes());
                    wire_value(v, &mut out);
                }
            }
            other => wire_value(other, &mut out),
        }
    }
    out
}

/// Asserts that records loaded from the binary form validate and evaluate as the same records loaded as JSON values.
fn assert_wire_alike(engine: &Engine, records: &[Json], expressions: &[&str], what: &str) {
    let loaded = engine.load(records);
    let wired = engine.load_wire(&wire_records(engine, records)).expect("well-formed binary records");
    assert_eq!(wired.reports(), loaded.reports(), "{what}: reports");
    assert_eq!(wired.rejected_paths(), loaded.rejected_paths(), "{what}: rejected paths");
    for text in expressions {
        if let Ok(rule) = engine.compile(text) {
            assert_eq!(
                format!("{:?}", rule.outcomes_loaded(&wired).unwrap()),
                format!("{:?}", rule.outcomes_loaded(&loaded).unwrap()),
                "{what}: {text}"
            );
        }
    }
}

/// Records written in the binary form the npm package sends validate and evaluate exactly as the same records read
/// as JSON, in both modes, for every eval file and for objects the corpus records do not have.
#[test]
fn binary_records_validate_alike() {
    let mut checked = 0;
    for p in files("eval") {
        let doc = load(&p);
        let (recs, _) = records(&doc);
        let expressions: Vec<&str> =
            doc["cases"].as_array().unwrap().iter().map(|c| c["expression"].as_str().unwrap()).collect();
        for mode in [amino_core::Mode::Loose, amino_core::Mode::Strict] {
            let engine = builder(&doc).and_then(|b| b.mode(mode).build()).expect("eval file schema loads");
            assert_wire_alike(&engine, &recs, &expressions, &format!("{} {mode:?}", rel(&p)));
            checked += recs.len();
        }
    }
    assert!(checked > 100, "only {checked} records checked");
    let schema =
        "struct Meta { tier: Int, tags: List[Str]? }\nstruct Box { meta: Meta }\nmeta: Meta?\nbox: Box\nname: Str";
    let odd = Json::parse(
        r#"[
            {"meta": {"tier": 1, "tier": 2, "x": [1, {"y": null}]}, "box": {"meta": {"tier": 3}}, "name": "a"},
            {"meta": "oops", "box": {"meta": "oops"}, "name": 5},
            {"meta": null, "box": null},
            {"meta": {}, "box": {}},
            {"meta": {"tier": 1.5, "tags": ["a", 2]}, "box": {"meta": {"tier": 1, "tags": null}}},
            {"meta": [], "box": [], "name": "b", "name": "c"},
            {"meta": {"tier": 9007199254740993, "tags": []}, "box": {"meta": {"tier": -0.0}}},
            [1, 2],
            "record",
            null
        ]"#,
    )
    .unwrap();
    let Json::Array(mut odd) = odd else { panic!("records") };
    odd.push(Json::Object(vec![
        ("meta".into(), Json::Object(vec![("tier".into(), Json::Opaque), ("tags".into(), Json::NotScalar)])),
        ("box".into(), Json::Object(vec![("meta".into(), Json::Object(vec![("tier".into(), Json::int(4))]))])),
        ("name".into(), Json::NotScalar),
    ]));
    let expressions = ["meta.tier = 2", "meta is missing", "box.meta.tier > 2", "name = 'c'", "meta.tags is missing"];
    for mode in [amino_core::Mode::Loose, amino_core::Mode::Strict] {
        let engine = Engine::builder(schema).mode(mode).build().unwrap();
        assert_wire_alike(&engine, &odd, &expressions, &format!("odd records {mode:?}"));
    }
}
