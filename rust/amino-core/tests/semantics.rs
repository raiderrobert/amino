//! Behaviour the corpus cannot express yet: SPEC.md Appendix A, nesting depth, functions, and record validation.

#![cfg(all(feature = "json", feature = "regex"))]

use std::sync::Arc;

use amino_core::eval::Outcome;
use amino_core::record::Json;
use amino_core::value::Value;
use amino_core::{Code, Engine, Fixity, LANGUAGE_VERSION, Mode, OperatorDef};

fn code(engine: &Engine, text: &str) -> &'static str {
    match engine.check(text) {
        Ok(_) => "ok",
        Err(e) => e.code.as_str(),
    }
}

#[test]
fn appendix_a_worked_example() {
    let engine = Engine::new(
        "id: Int\nscore: Int?\nstate_code: Str {exactLength: 2}\nstruct Meta { tier: Int {min: 1} }\nmeta: Meta",
    )
    .unwrap();
    let text = "not (score < 600 and state_code in ['CA', 'NY']) or meta.tier >= 2";
    let rule = engine.compile(text).unwrap();
    let limited = Engine::builder(
        "id: Int\nscore: Int?\nstate_code: Str {exactLength: 2}\nstruct Meta { tier: Int {min: 1} }\nmeta: Meta",
    )
    .max_depth(2)
    .build()
    .unwrap();
    assert_eq!(code(&limited, text), "depth_exceeded");
    let records = [
        r#"{"id": 1, "score": 580, "state_code": "CA", "meta": {"tier": 1}}"#,
        r#"{"id": 2, "score": 700, "state_code": "CA", "meta": {"tier": 1}}"#,
        r#"{"id": 3, "state_code": "CA", "meta": {"tier": 1}}"#,
        r#"{"id": 4, "score": 580, "state_code": "California", "meta": {"tier": 0}}"#,
    ];
    let records: Vec<Json> = records.iter().map(|r| Json::parse(r).unwrap()).collect();
    assert_eq!(rule.filter(&records).unwrap(), vec![false, true, false, false]);
    let (_, warnings) = engine.validate_record(&records[3]).unwrap();
    assert_eq!(warnings, vec!["state_code".to_owned(), "meta.tier".to_owned()]);
}

#[test]
fn nesting_depth_counts_groups_lists_arguments_and_prefix_operators() {
    let schema = "a: Bool\nscore: Int\nf: (x: Bool, y: List[Int]) -> Bool\ng: () -> Bool";
    let at = |d: usize| Engine::builder(schema).max_depth(d).build().unwrap();
    assert_eq!(code(&at(3), "((((score > 1))))"), "depth_exceeded");
    assert_eq!(code(&at(4), "((((score > 1))))"), "ok");
    assert_eq!(code(&at(1), "not not a"), "depth_exceeded");
    assert_eq!(code(&at(2), "not not a"), "ok");
    assert_eq!(code(&at(1), "f(a, [1, 2])"), "depth_exceeded");
    assert_eq!(code(&at(2), "f(a, [1, 2])"), "ok");
    assert_eq!(code(&at(1), "(g())"), "ok");
    assert_eq!(code(&at(1), "(((("), "depth_exceeded");
    assert_eq!(code(&at(4), "(((("), "syntax");
}

#[test]
fn order_of_checks() {
    let engine = Engine::new("name: Str\nscore: Int\nf: (x: Int) -> Bool").unwrap();
    assert_eq!(code(&engine, "missing = 1 1"), "syntax");
    assert_eq!(code(&engine, "nope(missing)"), "unknown_field");
    assert_eq!(code(&engine, "name = 5 and missing > 1"), "type_mismatch");
    assert_eq!(code(&engine, "missing = 9223372036854775808"), "syntax");
    assert_eq!(code(&engine, "score > -9223372036854775808"), "ok");
    assert_eq!(code(&engine, "score in [[1]]"), "type_mismatch");
    assert_eq!(code(&engine, "score in ([1, 2])"), "ok");
}

#[test]
fn functions_follow_section_9_5() {
    let engine =
        Engine::builder("s: Str?\nn: Int?\nlower: (x: Str) -> Str\nmaybe: (x: Int, y: Int?) -> Int?\nboom: () -> Bool")
            .function(
                "lower",
                Arc::new(|args| match &args[0] {
                    Some(Value::Str(s)) => Ok(Some(Value::Str(s.to_lowercase()))),
                    _ => Err("bad".into()),
                }),
            )
            .function(
                "maybe",
                Arc::new(|args| match (&args[0], &args[1]) {
                    (Some(Value::Int(x)), None) => Ok(Some(Value::Int(*x))),
                    (Some(Value::Int(_)), Some(_)) => Ok(None),
                    _ => Err("unreachable".into()),
                }),
            )
            .build()
            .unwrap();
    let rec = |t: &str| engine.validate_record(&Json::parse(t).unwrap()).unwrap().0;
    let m = |expr: &str, r: &str| engine.compile(expr).unwrap().matches(&rec(r)).unwrap();
    assert!(m("lower(s) = 'bob'", r#"{"s": "BOB"}"#));
    assert!(!m("lower(s) = 'bob'", r#"{}"#));
    assert!(!m("not (lower(s) = 'bob')", r#"{}"#));
    assert!(m("maybe(n) = 3", r#"{"n": 3}"#));
    assert!(!m("maybe(n, n) = 3", r#"{"n": 3}"#));
    assert!(!m("not (maybe(n, n) = 3)", r#"{"n": 3}"#));
    assert!(!m("boom()", r#"{}"#));
    assert!(!m("not boom()", r#"{}"#));
    assert_eq!(code(&engine, "maybe()"), "type_mismatch");
    assert_eq!(code(&engine, "maybe(1.5)"), "type_mismatch");
}

#[test]
fn record_validation_modes() {
    let schema =
        "id: Int\ntags: List[Str] {maxItems: 2}\nratio: Float\nstruct P { x: Int, y: Int? }\np: P\nps: List[P]?";
    let loose = Engine::new(schema).unwrap();
    let strict = Engine::builder(schema).mode(Mode::Strict).build().unwrap();
    let r =
        Json::parse(r#"{"id": 5.0, "tags": ["a", "b", "c"], "ratio": 1, "p": {"x": "1"}, "ps": [{"x": 1}, {"y": 2}]}"#)
            .unwrap();
    let (rec, warnings) = loose.validate_record(&r).unwrap();
    assert_eq!(warnings, vec!["tags", "p.x", "ps"]);
    assert_eq!(rec.fields[0], Some(Value::Int(5)));
    assert_eq!(rec.fields[2], Some(Value::Float(1.0)));
    assert_eq!(strict.validate_record(&r).unwrap_err().code, Code::RecordValidation);
    let ok = Json::parse(r#"{"id": 1, "tags": [], "ratio": 0.5, "p": {"x": 1, "y": null}}"#).unwrap();
    assert!(strict.validate_record(&ok).is_ok());
}

#[test]
fn constraints_follow_section_5_6() {
    let accept = [
        "a: Float {min: 0, max: 1.5}",
        "a: Str {minLength: 1, maxLength: 3, pattern: '[a-z]+'}",
        "a: Int {oneOf: [1, 2], const: 1}",
        "a: List[Int] {minItems: 1, maxItems: 3, unique: true}",
        "a: email {maxLength: 50}",
        "a: Float {oneOf: [1, 2.5], const: 1}",
        "a: List[Int?] {unique: true}",
    ];
    for s in accept {
        assert!(Engine::new(s).is_ok(), "{s}");
    }
    let reject = [
        "a: Int {min: 1, min: 2}",
        "a: Int {minLength: 1}",
        "a: Str {minLength: -1}",
        "a: Int {oneOf: [1.5]}",
        "struct Date { day: Int }",
        "a: Str {pattern: '(a{100}){101}'}",
        "a: List[Int] {min: 1}",
        "struct S { x: Int }\na: S {const: 1}",
        "a: Bool {unique: true}",
        "a: Str {pattern: '\\d+'}",
    ];
    for s in reject {
        assert_eq!(Engine::new(s).err().map(|e| e.code), Some(Code::SchemaValidation), "{s}");
    }
}

#[test]
fn outcomes_follow_section_9() {
    let engine = Engine::builder(
        "id: Int\nscore: Int?\nratio: (x: Float) -> Float\nboom: (x: Int) -> Int\nmail: (x: email) -> Bool",
    )
    .function("ratio", Arc::new(|args| Ok(args[0].clone())))
    .function("boom", Arc::new(|_| Err("boom".into())))
    .function("mail", Arc::new(|_| Ok(Some(Value::Bool(true)))))
    .build()
    .unwrap();
    let rec = |t: &str| engine.validate_record(&Json::parse(t).unwrap()).unwrap().0;
    let outcome = |expr: &str, r: &str| engine.compile(expr).unwrap().outcome(&rec(r));
    assert_eq!(outcome("ratio(score)", r#"{"id": 1, "score": 3}"#), Outcome::Value(Value::Float(3.0)));
    assert_eq!(outcome("score > 1", r#"{"id": 1}"#), Outcome::Unknown);
    assert!(matches!(outcome("boom(score) > 1", r#"{"id": 1, "score": 3}"#), Outcome::Error(_)));
    assert!(matches!(outcome("boom(score) > 1 or score is missing", r#"{"id": 1, "score": 3}"#), Outcome::Error(_)));
    assert_eq!(
        outcome("boom(score) > 1 or score is not missing", r#"{"id": 1, "score": 3}"#),
        Outcome::Value(Value::Bool(true))
    );
    assert!(matches!(outcome("mail('not an email')", r#"{"id": 1}"#), Outcome::Error(_)));
    assert_eq!(outcome("mail('a@b.co')", r#"{"id": 1}"#), Outcome::Value(Value::Bool(true)));
    assert_eq!(engine.compile("score").unwrap().matches(&rec(r#"{"id": 1}"#)).unwrap_err().code, Code::TypeMismatch);
}

#[test]
fn incomplete_structs_and_exact_numbers() {
    let engine = Engine::new("struct P { x: Int, y: Str }\np: P?\nn: Int?\nf: Float?").unwrap();
    let rec = |t: &str| engine.validate_record(&Json::parse(t).unwrap()).unwrap();
    let (r, warnings) = rec(r#"{"p": {"x": 1}, "n": 9007199254740993.0, "f": 9007199254740993}"#);
    assert_eq!(warnings, vec!["p.y"]);
    let m = |expr: &str| engine.compile(expr).unwrap().matches(&r).unwrap();
    assert!(m("p is missing"));
    assert!(m("p.x = 1"));
    assert!(m("n = 9007199254740993"));
    assert!(m("f = 9007199254740992"));
    let (_, warnings) = rec(r#"{"n": 1.5, "f": 1e400}"#);
    assert_eq!(warnings, vec!["n", "f"]);
}

#[test]
fn custom_operators_register_parse_and_evaluate() {
    let near = OperatorDef {
        token: "near".into(),
        fixity: Fixity::InfixNone,
        binding_power: 40,
        input_types: vec!["Int".into(), "Int".into()],
        result_type: "Bool".into(),
    };
    let engine = Engine::builder("a: Int?\nb: Int")
        .operator_with(
            near.clone(),
            Arc::new(|v| match (&v[0], &v[1]) {
                (Value::Int(x), Value::Int(y)) => Ok(Value::Bool((x - y).abs() <= 1)),
                _ => Err("not ints".into()),
            }),
        )
        .unwrap()
        .build()
        .unwrap();
    let rec = |t: &str| engine.validate_record(&Json::parse(t).unwrap()).unwrap().0;
    assert!(engine.compile("a near b").unwrap().matches(&rec(r#"{"a": 2, "b": 3}"#)).unwrap());
    assert_eq!(engine.compile("a near b").unwrap().outcome(&rec(r#"{"b": 3}"#)), Outcome::Unknown);
    assert_eq!(code(&engine, "a near b near a"), "syntax");
    let twice = Engine::builder("a: Int").operator(near.clone()).unwrap().operator(near);
    assert_eq!(twice.err().map(|e| e.code), Some(Code::OperatorConflict));
}

#[test]
fn text_must_be_scalar_values() {
    let engine = Engine::new("name: Str").unwrap();
    assert_eq!(engine.check_bytes(b"name = 'a\xffb'").unwrap_err().code, Code::Syntax);
    assert_eq!(engine.check_bytes(b"name = 'ab'").unwrap().type_name, "Bool");
    assert_eq!(Engine::builder_from_bytes(b"name: \xff").err().map(|e| e.code), Some(Code::SchemaParse));
    assert_eq!(LANGUAGE_VERSION, "0.1");
}
