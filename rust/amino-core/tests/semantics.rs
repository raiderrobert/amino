//! Behaviour the corpus cannot express yet: SPEC.md Appendix A, nesting depth, functions, and record validation.

#![cfg(all(feature = "json", feature = "regex"))]

use std::sync::Arc;

use amino_core::eval::Outcome;
use amino_core::record::Json;
use amino_core::types::Prim;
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
    assert!(loose.compile("id = 5").unwrap().matches(&rec).unwrap());
    assert!(loose.compile("ratio = 1.0").unwrap().matches(&rec).unwrap());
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
    let outcome = |expr: &str, r: &str| engine.compile(expr).unwrap().outcome(&rec(r)).unwrap();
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
    assert_eq!(engine.compile("a near b").unwrap().outcome(&rec(r#"{"b": 3}"#)).unwrap(), Outcome::Unknown);
    assert_eq!(code(&engine, "a near b near a"), "syntax");
    let twice = Engine::builder("a: Int").operator(near.clone()).unwrap().operator(near).unwrap().build();
    assert_eq!(twice.err().map(|e| e.code), Some(Code::OperatorConflict));
}

#[test]
fn text_must_be_scalar_values() {
    let engine = Engine::new("name: Str").unwrap();
    assert_eq!(engine.check_bytes(b"name = 'a\xffb'").unwrap_err().code, Code::Syntax);
    assert_eq!(engine.check_bytes(b"name = 'ab'").unwrap().type_name, "Bool");
    assert_eq!(Engine::builder_from_bytes(b"name: \xff").err().map(|e| e.code), Some(Code::SchemaParse));
    assert_eq!(LANGUAGE_VERSION, "0.2");
}

fn op(token: &str, fixity: Fixity, bp: u32, inputs: &[&str], result: &str) -> OperatorDef {
    OperatorDef {
        token: token.into(),
        fixity,
        binding_power: bp,
        input_types: inputs.iter().map(|t| t.to_string()).collect(),
        result_type: result.into(),
    }
}

#[test]
fn records_are_bound_to_the_engine_that_validated_them() {
    let x = Engine::new("x: Int").unwrap();
    let y = Engine::new("y: Int").unwrap();
    let min = Engine::new("x: Int {min: 5}").unwrap();
    let strict = Engine::builder("x: Int {min: 5}").mode(Mode::Strict).build().unwrap();
    let json = [Json::parse(r#"{"x": 3}"#).unwrap()];
    let loaded = x.load(&json);
    let config = |r: amino_core::Result<Vec<bool>>| r.unwrap_err().code;
    assert_eq!(config(y.compile("y = 3").unwrap().filter_loaded(&loaded)), Code::Config);
    assert_eq!(config(min.compile("x = 3").unwrap().filter_loaded(&loaded)), Code::Config);
    assert_eq!(config(strict.compile("x = 3").unwrap().filter_loaded(&loaded)), Code::Config);
    assert_eq!(x.compile("x = 3").unwrap().filter_loaded(&loaded).unwrap(), vec![true]);
    assert_eq!(min.compile("x = 3").unwrap().filter(&json).unwrap(), vec![false]);
    let (record, _) = x.validate_record(&json[0]).unwrap();
    assert_eq!(min.compile("x = 3").unwrap().outcome(&record).unwrap_err().code, Code::Config);
    assert_eq!(x.clone().compile("x = 3").unwrap().outcome(&record).unwrap(), Outcome::Value(Value::Bool(true)));
    let strict_loaded = strict.load(&json);
    assert_eq!(strict_loaded.reports()[0].as_ref().unwrap_err().code, Code::RecordValidation);
    let outcomes = strict.compile("x = 3").unwrap().outcomes_loaded(&strict_loaded).unwrap();
    assert_eq!(outcomes[0].as_ref().unwrap_err().code, Code::RecordValidation);
    assert_eq!(min.load(&json).reports()[0].as_ref().unwrap(), &vec!["x".to_owned()]);
}

#[test]
fn a_missing_required_argument_wins_over_conversion() {
    let engine = Engine::builder("y: Int?\nf: (x: email, y: Int) -> Bool\nfive: () -> Int\nhalf: () -> Int")
        .function("f", Arc::new(|_| Ok(Some(Value::Bool(true)))))
        .function("five", Arc::new(|_| Ok(Some(Value::Float(5.0)))))
        .function("half", Arc::new(|_| Ok(Some(Value::Float(5.5)))))
        .build()
        .unwrap();
    let rec = |t: &str| engine.validate_record(&Json::parse(t).unwrap()).unwrap().0;
    let outcome = |expr: &str, r: &str| engine.compile(expr).unwrap().outcome(&rec(r)).unwrap();
    assert_eq!(outcome("f('x', y)", "{}"), Outcome::Unknown);
    assert!(matches!(outcome("f('x', y)", r#"{"y": 1}"#), Outcome::Error(_)));
    assert_eq!(outcome("f('a@b.co', y)", r#"{"y": 1}"#), Outcome::Value(Value::Bool(true)));
    assert_eq!(outcome("five()", "{}"), Outcome::Value(Value::Int(5)));
    assert!(matches!(outcome("half()", "{}"), Outcome::Error(_)));
}

#[test]
fn name_tokens_are_keyword_operators() {
    let engine = Engine::builder("x: Int\n_x: Str\n_: (x: Int) -> Str")
        .operator(op("_", Fixity::Prefix, 50, &["Int"], "Bool"))
        .unwrap()
        .operator(op("_1", Fixity::InfixLeft, 60, &["Int", "Int"], "Int"))
        .unwrap()
        .build()
        .unwrap();
    let ty = |t: &str| engine.check(t).map(|c| c.type_name).unwrap_or_else(|e| e.code.as_str().to_owned());
    assert_eq!(ty("_(x)"), "Str");
    assert_eq!(ty("_x"), "Str");
    assert_eq!(ty("_ x"), "Bool");
    assert_eq!(ty("_ (x)"), "Bool");
    assert_eq!(ty("x _1 x"), "Int");
    assert_eq!(ty("x _1x"), "syntax");
}

#[test]
fn operator_signatures_compare_resolved_types() {
    let b = Engine::builder("xs: List[Int]")
        .operator(op("~", Fixity::Prefix, 50, &["List[Int]"], "Bool"))
        .unwrap()
        .operator(op("~", Fixity::Prefix, 50, &["List[ Int ]"], "Bool"))
        .unwrap();
    assert_eq!(b.build().err().map(|e| e.code), Some(Code::OperatorConflict));
}

#[test]
fn only_bool_itself_can_match() {
    let engine =
        Engine::builder("flag: Flag").custom_type("Flag", Prim::Bool, Arc::new(|_| true)).unwrap().build().unwrap();
    let rec = engine.validate_record(&Json::parse(r#"{"flag": true}"#).unwrap()).unwrap().0;
    let flag = engine.compile("flag").unwrap();
    assert_eq!(flag.type_name(), "Flag");
    assert_eq!(flag.matches(&rec).unwrap_err().code, Code::TypeMismatch);
    assert_eq!(flag.outcome(&rec).unwrap(), Outcome::Value(Value::Bool(true)));
    assert!(engine.compile("flag and true").unwrap().matches(&rec).unwrap());
    assert!(
        engine
            .compile("not flag")
            .unwrap()
            .matches(&Engine::validate_record(&engine, &Json::parse(r#"{"flag": false}"#).unwrap()).unwrap().0)
            .unwrap()
    );
}

#[test]
fn whitespace_inside_a_construct_counts_toward_depth() {
    let engine = Engine::builder("a: Bool\nf: () -> Bool\ng: (x: List[Int]) -> Bool").max_depth(1).build().unwrap();
    assert_eq!(code(&engine, "(f())"), "ok");
    assert_eq!(code(&engine, "(f( ))"), "depth_exceeded");
    assert_eq!(code(&engine, "f( )"), "ok");
    assert_eq!(code(&engine, "g([])"), "ok");
    assert_eq!(code(&engine, "g([ ])"), "depth_exceeded");
    assert_eq!(code(&engine, "( a )"), "ok");
}

#[test]
fn configured_limits_fit_a_small_stack() {
    const TOKENS: [&str; 12] = ["~", "|", "&", "^", "#", ";", "<=>", "||", "&&", "^^", "##", ";;"];
    std::thread::Builder::new()
        .stack_size(128 * 1024)
        .spawn(|| {
            let mut b = Engine::builder("a: Bool").max_depth(1000).max_length(1_000_000);
            for (i, t) in TOKENS.iter().enumerate() {
                let fixity = if i % 2 == 0 { Fixity::InfixRight } else { Fixity::InfixLeft };
                b = b
                    .operator_with(
                        op(t, fixity, 50 + 5 * i as u32, &["Bool", "Bool"], "Bool"),
                        Arc::new(|v| Ok(v[0].clone())),
                    )
                    .unwrap();
            }
            let engine = b.build().unwrap();
            let rec = engine.validate_record(&Json::parse(r#"{"a": true}"#).unwrap()).unwrap().0;
            let chain = |op: &str| {
                let mut s = String::from("a");
                while s.len() < 999_990 {
                    s.push_str(op);
                }
                s
            };
            let mut deep = String::new();
            for _ in 0..500 {
                deep.push_str("a or a and not a = ");
                for t in TOKENS {
                    deep.push_str(&format!("a {t} "));
                }
                deep.push('(');
            }
            deep.push('a');
            deep.push_str(&")".repeat(500));
            for text in [chain(" or a"), chain(" ~ a"), chain(" | a"), deep] {
                let rule = engine.compile(&text).unwrap();
                assert!(matches!(rule.outcome(&rec).unwrap(), Outcome::Value(Value::Bool(_))));
            }
            let too_deep = format!("{}a{}", "(".repeat(1001), ")".repeat(1001));
            assert_eq!(engine.check(&too_deep).unwrap_err().code, Code::DepthExceeded);
        })
        .unwrap()
        .join()
        .unwrap();
}

#[test]
fn float_zero_is_positive_zero() {
    let positive = |v: &Outcome| matches!(v, Outcome::Value(Value::Float(f)) if *f == 0.0 && f.is_sign_positive());
    let engine = Engine::builder("f: Float?\nid: (x: Float) -> Float\nmk: () -> Float")
        .function("id", Arc::new(|args| Ok(args[0].clone())))
        .function("mk", Arc::new(|_| Ok(Some(Value::Float(-0.0)))))
        .operator_with(op("~", Fixity::Prefix, 50, &["Float"], "Float"), Arc::new(|_| Ok(Value::Float(-0.0))))
        .unwrap()
        .build()
        .unwrap();
    let records =
        [r#"{"f": -0.0}"#, r#"{"f": -0}"#, r#"{"f": -1e-400}"#, r#"{"f": 0}"#].map(|r| Json::parse(r).unwrap());
    let native = Json::Object(vec![("f".into(), Json::float(-0.0))]);
    for record in records.iter().chain([&native]) {
        let rec = engine.validate_record(record).unwrap().0;
        for expr in ["f", "id(f)", "mk()", "~f", "-0.0", "id(-0.0)"] {
            let o = engine.compile(expr).unwrap().outcome(&rec).unwrap();
            assert!(positive(&o), "{expr} on {record:?}: {o:?}");
        }
    }
}

#[test]
fn the_checked_tree_is_listed_in_post_order() {
    use amino_core::TreeNode as T;
    let engine = Engine::builder("a: Int\nb: Bool?\nf: (x: Int) -> Int")
        .operator(op("^", Fixity::InfixRight, 70, &["Int", "Int"], "Int"))
        .unwrap()
        .build()
        .unwrap();
    let (nodes, ty) = engine.tree("not (a = 1 or b) and f(a ^ a ^ 2) in [1, 2.5] and (b) is not missing").unwrap();
    assert_eq!(ty, "Bool");
    let shape: Vec<String> = nodes
        .iter()
        .map(|n| match n {
            T::Literal { value, type_name } => format!("{value}:{type_name}"),
            T::Field { path, type_name } => format!("{path}:{type_name}"),
            T::Call { name, args, type_name } => format!("{name}/{args}:{type_name}"),
            T::Prefix { token, custom, .. } => format!("pre {token} {custom:?}"),
            T::Infix { token, custom, type_name } => format!("{token} {custom:?}:{type_name}"),
            T::Presence { negated } => format!("presence {negated}"),
        })
        .collect();
    assert_eq!(
        shape,
        [
            "a:Int",
            "1:Int",
            "= None:Bool",
            "b:Bool",
            "or None:Bool",
            "pre not None",
            "a:Int",
            "a:Int",
            "2:Int",
            "^ Some(0):Int",
            "^ Some(0):Int",
            "f/1:Int",
            "[1, 2.5]:List[Int|Float]",
            "in None:Bool",
            "and None:Bool",
            "b:Bool",
            "presence true",
            "and None:Bool",
        ]
    );
    assert_eq!(engine.tree("a >").unwrap_err().code, Code::Syntax);
}

#[test]
fn schema_export_denotes_the_same_schema() {
    let corpus = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../spec/conformance");
    let mut schemas = Vec::new();
    for kind in ["schema", "parse", "eval"] {
        for entry in std::fs::read_dir(corpus.join(kind)).unwrap() {
            let doc: serde_json::Value =
                serde_json::from_str(&std::fs::read_to_string(entry.unwrap().path()).unwrap()).unwrap();
            if let Some(s) = doc.get("schema").and_then(|s| s.as_str()) {
                schemas.push(s.to_owned());
            }
            for case in doc["cases"].as_array().unwrap() {
                if case["expect"] == "accept"
                    && let Some(s) = case.get("schema").and_then(|s| s.as_str())
                {
                    schemas.push(s.to_owned());
                }
            }
        }
    }
    schemas.push("struct P { x: Int {min: -1, max: 2.5}, tags: List[Str?|Int] {maxItems: 3, unique: true} }\np: P?\ncode: Str {pattern: '[A-Z]{2}', oneOf: ['AB', 'CD']}\nratio: Float {const: 0.000001}\nflag: Bool {const: false}\nf: (a: Int, b: P?) -> List[Int]?".into());
    let mut checked = 0;
    for text in &schemas {
        let Ok(engine) = Engine::new(text) else { continue };
        let exported = engine.schema().export();
        assert!(amino_core::schema::parse::matches_grammar(&exported), "{exported}");
        let again = Engine::new(&exported).unwrap_or_else(|e| panic!("{exported}\n{e}"));
        assert_eq!(again.schema().export(), exported);
        checked += 1;
    }
    assert!(checked > 50, "{checked}");
}

#[test]
fn struct_values_keep_their_struct_through_unions() {
    use std::sync::Mutex;
    let seen: Arc<Mutex<Vec<Option<Value>>>> = Arc::default();
    let (by_f, by_g, by_op) = (seen.clone(), seen.clone(), seen.clone());
    let schema = "struct A { a: Str }\nstruct B { b: Str }\nitems: List[A|B]\n\
                  f: (v: List[A|B]) -> Bool\ng: (v: List[B|A]) -> Bool";
    let engine = Engine::builder(schema)
        .function(
            "f",
            Arc::new(move |args| {
                by_f.lock().unwrap().push(args[0].clone());
                Ok(Some(Value::Bool(true)))
            }),
        )
        .function(
            "g",
            Arc::new(move |args| {
                by_g.lock().unwrap().push(args[0].clone());
                Ok(Some(Value::Bool(true)))
            }),
        )
        .operator_with(
            op("~", Fixity::Prefix, 50, &["List[A|B]"], "Bool"),
            Arc::new(move |args| {
                by_op.lock().unwrap().push(Some(args[0].clone()));
                Ok(Value::Bool(true))
            }),
        )
        .unwrap()
        .build()
        .unwrap();
    let records = [Json::parse(r#"{"items": [{"b": "B"}, {"a": "A"}]}"#).unwrap()];
    for text in ["f(items)", "~items", "g(items)"] {
        assert_eq!(engine.compile(text).unwrap().filter(&records).unwrap(), [true], "{text}");
    }
    let s = |v: &str| Some(Value::Str(v.into()));
    let as_read = Some(Value::List(vec![Some(Value::Struct(1, vec![s("B")])), Some(Value::Struct(0, vec![s("A")]))]));
    assert_eq!(*seen.lock().unwrap(), [as_read.clone(), as_read.clone(), as_read]);
}

#[test]
fn data_equality_compares_structs_by_field_name() {
    let engine = Engine::builder(
        "struct A { x: Int }\nstruct B { x: Int }\nstruct C { y: Int }\nab: List[A|B] {unique: true}\n\
         ac: List[A|C] {unique: true}",
    )
    .mode(Mode::Strict)
    .build()
    .unwrap();
    let rejected = engine.load(&[
        Json::parse(r#"{"ab": [{"x": 1}, {"x": 1}], "ac": []}"#).unwrap(),
        Json::parse(r#"{"ab": [], "ac": [{"x": 1}, {"y": 1}]}"#).unwrap(),
        Json::parse(r#"{"ab": [], "ac": [], "other": 1}"#).unwrap(),
    ]);
    assert!(rejected.reports()[0].is_err());
    assert!(rejected.reports()[1].is_ok());
    assert!(rejected.reports()[2].is_ok());
    assert_eq!(rejected.rejected_paths(), [vec!["ab".to_owned()], vec![], vec![]]);
}

#[test]
fn opaque_values_never_conform_and_are_ignored_when_undeclared() {
    let engine = Engine::new("x: Int\ny: Str?").unwrap();
    let record = |y: Json| Json::Object(vec![("x".into(), Json::int(1)), ("y".into(), y), ("id".into(), Json::Opaque)]);
    let loaded = engine.load(&[record(Json::Null), record(Json::Opaque)]);
    assert_eq!(loaded.reports()[0].as_ref().unwrap(), &Vec::<String>::new());
    assert_eq!(loaded.reports()[1].as_ref().unwrap(), &vec!["y".to_owned()]);
    assert_eq!(engine.compile("x = 1").unwrap().filter_loaded(&loaded).unwrap(), [true, true]);
}

#[test]
fn an_inconsistent_struct_from_a_callback_is_an_error() {
    let engine = Engine::builder("struct P { x: Int }\nmake: (n: Int) -> P\nn: Int")
        .function(
            "make",
            Arc::new(|args| {
                Ok(Some(match args[0] {
                    Some(Value::Int(0)) => Value::Struct(99, vec![]),
                    _ => Value::Struct(0, vec![]),
                }))
            }),
        )
        .build()
        .unwrap();
    let rule = engine.compile("make(n) is missing").unwrap();
    let outcomes = rule.outcomes(&[Json::parse(r#"{"n": 0}"#).unwrap(), Json::parse(r#"{"n": 1}"#).unwrap()]);
    for o in outcomes {
        assert!(matches!(o, Ok(Outcome::Error(_))), "{o:?}");
    }
}
