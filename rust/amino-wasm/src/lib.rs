//! WebAssembly bindings for amino-core.
//!
//! The npm package in `typescript/` is the public API. Validation results pass as tab-separated strings,
//! `ok\t<type>` or `err\t<code>\t<offset>\t<message>`, and everything else as small JSON texts, which keeps the
//! generated glue small and needs no JavaScript object construction on the Rust side. Offsets count Unicode scalar
//! values. In JSON this module writes, an integer outside JavaScript's safe range is `{"$bigint":"<digits>"}`, and a
//! literal `Float` is `{"$float":"<digits>"}`, the decimal digits of its IEEE 754 bits, which keeps float formatting
//! out of the validator build. No struct can be mistaken for either, since a field name cannot contain `$`.
//!
//! Three builds come from the features: `full` (default: evaluation, with the `regex` crate for `pattern`),
//! `browser` (`eval` without `regex`: `pattern` is matched by the host's `RegExp`), and `validator` (no features).

#[cfg(feature = "eval")]
use amino_core::expr::check::TreeNode;
#[cfg(feature = "eval")]
use amino_core::literal::Lit;
#[cfg(feature = "eval")]
use amino_core::schema::parse::{Decl, FieldDecl, TypeExpr, TypeKind, parse_schema as parse_decls};
use amino_core::types::{Prim, Validator};
use amino_core::{Engine as CoreEngine, EngineBuilder, Error, Fixity, Mode, OperatorDef, Preset};
use wasm_bindgen::prelude::*;

#[cfg(all(not(target_feature = "atomics"), target_family = "wasm"))]
#[global_allocator]
static TALC: talc::wasm::WasmDynamicTalc = talc::wasm::new_wasm_dynamic_allocator();

#[cfg(all(feature = "eval", not(feature = "regex")))]
#[wasm_bindgen(inline_js = "const cache = new Map();
function compiled(source) {
  let re = cache.get(source);
  if (re === undefined) {
    if (cache.size >= 256) cache.clear();
    re = new RegExp(source, 'u');
    cache.set(source, re);
  }
  return re;
}
export function pattern_test(source, value) {
  try {
    return compiled(source).test(value);
  } catch {
    return false;
  }
}
export function pattern_check(source) {
  try {
    compiled(source);
    return true;
  } catch {
    return false;
  }
}")]
extern "C" {
    fn pattern_test(source: &str, value: &str) -> bool;
    fn pattern_check(source: &str) -> bool;
}

fn encode_error(e: &Error, text: &str) -> String {
    let offset = e.char_offset(text).map(|o| o.to_string()).unwrap_or_default();
    format!("err\t{}\t{}\t{}", e.code.as_str(), offset, e.message)
}

fn throw(e: &Error, text: &str) -> JsValue {
    JsValue::from_str(&encode_error(e, text))
}

fn config_error(msg: impl Into<String>) -> Error {
    Error::new(amino_core::Code::Config, msg)
}

/// A named preset, or an explicit list written as a line break followed by each token and a line break, so the list
/// `["standard"]` and the list holding an empty token stay apart from the named preset and from the empty list.
fn preset(operators: &str) -> Result<Preset, Error> {
    match operators.strip_prefix('\n') {
        Some(list) => Preset::list(&list.split_terminator('\n').collect::<Vec<_>>()),
        None => Preset::named(operators),
    }
}

#[cfg(feature = "eval")]
fn json_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// The largest integer JavaScript represents exactly, 2^53 − 1.
#[cfg(feature = "eval")]
const MAX_SAFE_INTEGER: i64 = 9_007_199_254_740_991;

#[cfg(feature = "eval")]
fn json_int(i: i64) -> String {
    if (-MAX_SAFE_INTEGER..=MAX_SAFE_INTEGER).contains(&i) { i.to_string() } else { format!("{{\"$bigint\":\"{i}\"}}") }
}

#[cfg(feature = "eval")]
fn json_lit(l: &Lit) -> String {
    match l {
        Lit::Int(i) => json_int(*i),
        Lit::Float(f) => format!("{{\"$float\":\"{}\"}}", f.to_bits()),
        Lit::Str(s) => json_string(s),
        Lit::Bool(b) => b.to_string(),
        Lit::List(items) => format!("[{}]", items.iter().map(json_lit).collect::<Vec<_>>().join(",")),
    }
}

/// A type expression as `{"name":…,"optional":…}` or `{"list":[…],"optional":…}`.
#[cfg(feature = "eval")]
fn json_type(t: &TypeExpr) -> String {
    match &t.kind {
        TypeKind::Name(n) => format!("{{\"name\":{},\"optional\":{}}}", json_string(n), t.optional),
        TypeKind::List(elems) => format!(
            "{{\"list\":[{}],\"optional\":{}}}",
            elems.iter().map(json_type).collect::<Vec<_>>().join(","),
            t.optional
        ),
    }
}

#[cfg(feature = "eval")]
fn json_field(f: &FieldDecl) -> String {
    let constraints: Vec<String> =
        f.constraints.iter().map(|c| format!("[{},{}]", json_string(&c.key), json_lit(&c.value))).collect();
    format!(
        "{{\"field\":{},\"type\":{},\"constraints\":[{}]}}",
        json_string(&f.name),
        json_type(&f.ty),
        constraints.join(",")
    )
}

#[cfg(feature = "eval")]
fn json_decl(d: &Decl) -> String {
    match d {
        Decl::Field(f) => json_field(f),
        Decl::Struct(s) => format!(
            "{{\"struct\":{},\"fields\":[{}]}}",
            json_string(&s.name),
            s.fields.iter().map(json_field).collect::<Vec<_>>().join(",")
        ),
        Decl::Func(f) => {
            let params: Vec<String> =
                f.params.iter().map(|p| format!("[{},{}]", json_string(&p.name), json_type(&p.ty))).collect();
            format!(
                "{{\"function\":{},\"params\":[{}],\"result\":{}}}",
                json_string(&f.name),
                params.join(","),
                json_type(&f.result)
            )
        }
    }
}

#[cfg(feature = "eval")]
fn json_tree_node(n: &TreeNode) -> String {
    let custom = |c: &Option<usize>| c.map_or_else(|| "null".to_owned(), |c| c.to_string());
    match n {
        TreeNode::Literal { value, type_name } => {
            format!("[\"literal\",{},{}]", json_lit(value), json_string(type_name))
        }
        TreeNode::Field { path, type_name } => format!("[\"field\",{},{}]", json_string(path), json_string(type_name)),
        TreeNode::Call { name, args, type_name } => {
            format!("[\"call\",{},{args},{}]", json_string(name), json_string(type_name))
        }
        TreeNode::Prefix { token, custom: c, type_name } => {
            format!("[\"prefix\",{},{},{}]", json_string(token), custom(c), json_string(type_name))
        }
        TreeNode::Infix { token, custom: c, type_name } => {
            format!("[\"infix\",{},{},{}]", json_string(token), custom(c), json_string(type_name))
        }
        TreeNode::Presence { negated } => format!("[\"presence\",{negated}]"),
    }
}

/// Parses schema text without validating it. Returns its declarations as a JSON array of
/// `{"field":name,"type":T,"constraints":[[key,value]…]}`, `{"struct":name,"fields":[…]}`, and
/// `{"function":name,"params":[[name,T]…],"result":T}`. Throws an encoded error string.
#[cfg(feature = "eval")]
#[wasm_bindgen]
pub fn parse_schema(text: &str) -> Result<String, JsValue> {
    let decls = parse_decls(text).map_err(|e| throw(&e, text))?;
    Ok(format!("[{}]", decls.iter().map(json_decl).collect::<Vec<_>>().join(",")))
}

/// The version of SPEC.md the core follows.
#[wasm_bindgen]
pub fn language_version() -> String {
    amino_core::LANGUAGE_VERSION.to_owned()
}

fn fixity(text: &str) -> Result<Fixity, Error> {
    Ok(match text {
        "prefix" => Fixity::Prefix,
        "left" => Fixity::InfixLeft,
        "right" => Fixity::InfixRight,
        "none" => Fixity::InfixNone,
        _ => return Err(config_error("a fixity must be prefix, left, right, or none")),
    })
}

fn accept_all() -> Validator {
    std::sync::Arc::new(|_: &amino_core::value::Value| true)
}

/// One registration, as the TypeScript package writes it on a line of tab-separated fields:
/// `T name base callable`, `O token fixity binding-power result callable input…`, or `F name callable`, where
/// `callable` is the index of a JavaScript function, or empty for none.
enum Registration {
    Type {
        name: String,
        base: Prim,
        callable: Option<u32>,
    },
    Operator {
        def: OperatorDef,
        callable: Option<u32>,
    },
    #[cfg_attr(not(feature = "eval"), allow(dead_code))]
    Function {
        name: String,
        callable: u32,
    },
}

/// A decimal number, or `None` for text that is empty or not one.
fn number(text: &str) -> Option<u32> {
    if text.is_empty() {
        return None;
    }
    text.bytes().try_fold(0u32, |n, b| n.checked_mul(10)?.checked_add(char::from(b).to_digit(10)?))
}

fn callable(field: Option<&str>) -> Option<u32> {
    field.and_then(number)
}

fn registrations(text: &str) -> Result<Vec<Registration>, Error> {
    let bad = || config_error("malformed registration");
    let mut out = Vec::new();
    for line in text.split('\n').filter(|l| !l.is_empty()) {
        let fields: Vec<&str> = line.split('\t').collect();
        out.push(match fields.as_slice() {
            ["T", name, base, rest @ ..] => Registration::Type {
                name: (*name).to_owned(),
                base: Prim::from_name(base)
                    .ok_or_else(|| config_error("a base type must be Int, Float, Str, or Bool"))?,
                callable: callable(rest.first().copied()),
            },
            ["O", token, fix, bp, result, index, inputs @ ..] => Registration::Operator {
                def: OperatorDef {
                    token: (*token).to_owned(),
                    fixity: fixity(fix)?,
                    binding_power: number(bp)
                        .ok_or_else(|| config_error("binding power must be a positive integer"))?,
                    input_types: inputs.iter().map(|t| (*t).to_owned()).collect(),
                    result_type: (*result).to_owned(),
                },
                callable: callable(Some(index)),
            },
            ["F", name, index] => {
                Registration::Function { name: (*name).to_owned(), callable: callable(Some(index)).ok_or_else(bad)? }
            }
            _ => return Err(bad()),
        });
    }
    Ok(out)
}

#[cfg(feature = "eval")]
mod host {
    //! Calls into JavaScript for custom type validators, function implementations, and custom operator
    //! implementations. The closures the core holds keep only an engine number and an index; the TypeScript
    //! package keeps the functions, where JavaScript's garbage collector sees them.

    use std::cell::RefCell;
    use std::sync::{Arc, OnceLock};

    use amino_core::eval::{FunctionImpl, OperatorImpl};
    use amino_core::record::Json;
    use amino_core::schema::Schema;
    use amino_core::types::{Ty, Validator};
    use amino_core::value::Value;
    use wasm_bindgen::prelude::*;

    use super::{json_int, json_string};

    #[wasm_bindgen]
    extern "C" {
        /// The TypeScript package's dispatcher: `call(engine, index, argumentsJson)` returns `ok\t<json>` with the
        /// function's result, or `err\t<message>` when it threw.
        pub type Host;

        #[wasm_bindgen(method, structural)]
        fn call(this: &Host, engine: u32, index: u32, args: &str) -> String;
    }

    thread_local! {
        static HOST: RefCell<Option<Host>> = const { RefCell::new(None) };
    }

    /// Sets the dispatcher every engine calls JavaScript through.
    #[wasm_bindgen]
    pub fn set_host(host: Host) {
        HOST.with(|h| *h.borrow_mut() = Some(host));
    }

    fn invoke(engine: u32, index: u32, args: &str) -> Result<String, String> {
        let reply = HOST
            .with(|h| h.borrow().as_ref().map(|h| h.call(engine, index, args)))
            .ok_or("no JavaScript host is set")?;
        match reply.split_once('\t') {
            Some(("ok", json)) => Ok(json.to_owned()),
            Some((_, message)) => Err(message.to_owned()),
            None => Err(reply),
        }
    }

    /// What the closures of one engine's registrations need once the engine is built.
    #[derive(Default)]
    pub struct Shared {
        pub schema: OnceLock<Schema>,
        /// Each custom operator's resolved result type, in registration order.
        pub operators: OnceLock<Vec<Ty>>,
    }

    /// A value as JSON for JavaScript: a struct is an object with every field of its struct, `null` for a missing
    /// one.
    fn value_json(schema: &Schema, v: &Value, out: &mut String) {
        match v {
            Value::Int(i) => out.push_str(&json_int(*i)),
            Value::Float(f) => out.push_str(&f.to_string()),
            Value::Str(s) => out.push_str(&json_string(s)),
            Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
            Value::List(items) => {
                out.push('[');
                for (i, it) in items.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    optional_json(schema, it.as_ref(), out);
                }
                out.push(']');
            }
            Value::Struct(s, fields) | Value::Incomplete(s, fields) => {
                out.push('{');
                if let Some(st) = schema.structs.get(*s) {
                    for (i, (f, fv)) in st.fields.iter().zip(fields).enumerate() {
                        if i > 0 {
                            out.push(',');
                        }
                        out.push_str(&json_string(&f.name));
                        out.push(':');
                        optional_json(schema, fv.as_ref(), out);
                    }
                }
                out.push('}');
            }
        }
    }

    fn optional_json(schema: &Schema, v: Option<&Value>, out: &mut String) {
        match v {
            Some(v) => value_json(schema, v, out),
            None => out.push_str("null"),
        }
    }

    fn args_json<'a>(schema: &Schema, args: impl Iterator<Item = Option<&'a Value>>) -> String {
        let mut out = String::from("[");
        for (i, a) in args.enumerate() {
            if i > 0 {
                out.push(',');
            }
            optional_json(schema, a, &mut out);
        }
        out.push(']');
        out
    }

    /// Reads what JavaScript returned as a value of the declared type, without constraints (SPEC.md §9.5 step 6).
    fn returned(json: &str, schema: &Schema, ty: &Ty) -> Result<Option<Value>, String> {
        let json = Json::parse(json)?;
        if matches!(json, Json::Null) {
            return Ok(None);
        }
        schema
            .conform_unconstrained(&json, ty)
            .map(Some)
            .ok_or_else(|| format!("returned a value that is not a {}", schema.type_name(ty)))
    }

    const NOT_BUILT: &str = "the engine is not built yet";

    pub fn validator(engine: u32, index: u32) -> Validator {
        Arc::new(move |v: &Value| {
            let mut out = String::from("[");
            match v {
                Value::Int(i) => out.push_str(&json_int(*i)),
                Value::Float(f) => out.push_str(&f.to_string()),
                Value::Str(s) => out.push_str(&json_string(s)),
                Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
                _ => return false,
            }
            out.push(']');
            invoke(engine, index, &out).is_ok_and(|r| r == "true")
        })
    }

    pub fn function(engine: u32, index: u32, shared: Arc<Shared>, name: String) -> FunctionImpl {
        Arc::new(move |args: &[Option<Value>]| {
            let schema = shared.schema.get().ok_or(NOT_BUILT)?;
            let (_, decl) = schema.function(&name).ok_or(NOT_BUILT)?;
            let reply = invoke(engine, index, &args_json(schema, args.iter().map(Option::as_ref)))?;
            returned(&reply, schema, &decl.result.ty)
        })
    }

    pub fn operator(engine: u32, index: u32, shared: Arc<Shared>, operator: usize) -> OperatorImpl {
        Arc::new(move |operands: &[Value]| {
            let schema = shared.schema.get().ok_or(NOT_BUILT)?;
            let result = shared.operators.get().and_then(|o| o.get(operator)).ok_or(NOT_BUILT)?;
            let reply = invoke(engine, index, &args_json(schema, operands.iter().map(Some)))?;
            returned(&reply, schema, result)?.ok_or_else(|| "returned null".to_owned())
        })
    }
}

/// Applies the registrations to a builder. Returns it with each custom operator's result type text.
#[cfg_attr(not(feature = "eval"), allow(unused_variables))]
fn register(
    mut b: EngineBuilder,
    schema: &str,
    regs: Vec<Registration>,
    engine: u32,
    #[cfg(feature = "eval")] shared: &std::sync::Arc<host::Shared>,
) -> Result<(EngineBuilder, Vec<String>), Error> {
    let mut results = Vec::new();
    #[cfg(feature = "eval")]
    let declared: Vec<String> = parse_decls(schema)
        .map(|d| {
            d.into_iter()
                .filter_map(|d| match d {
                    Decl::Func(f) => Some(f.name),
                    _ => None,
                })
                .collect()
        })
        .unwrap_or_default();
    for r in regs {
        b = match r {
            Registration::Type { name, base, callable } => {
                #[cfg(feature = "eval")]
                let validator = callable.map_or_else(accept_all, |i| host::validator(engine, i));
                #[cfg(not(feature = "eval"))]
                let validator = accept_all();
                b.custom_type(&name, base, validator)?
            }
            Registration::Operator { def, callable } => {
                results.push(def.result_type.clone());
                match callable {
                    #[cfg(feature = "eval")]
                    Some(i) => {
                        let implementation = host::operator(engine, i, shared.clone(), results.len() - 1);
                        b.operator_with(def, implementation)?
                    }
                    _ => b.operator(def)?,
                }
            }
            #[cfg(feature = "eval")]
            Registration::Function { name, callable } => {
                if declared.contains(&name) {
                    b.function(&name, host::function(engine, callable, shared.clone(), name.clone()))
                } else {
                    b
                }
            }
            #[cfg(not(feature = "eval"))]
            Registration::Function { .. } => b,
        };
    }
    Ok((b, results))
}

/// An engine: one schema with its operator preset, limits, record validation mode, and registrations.
#[wasm_bindgen]
pub struct Engine {
    inner: CoreEngine,
}

#[wasm_bindgen]
impl Engine {
    /// `operators` is a preset as `preset` reads it; `registrations` is one
    /// registration per line (see `Registration`); `engine` is the number the TypeScript package calls this engine's
    /// JavaScript functions by. Throws an encoded error string.
    #[wasm_bindgen(constructor)]
    pub fn new(
        schema: &str,
        operators: &str,
        max_length: u32,
        max_depth: u32,
        strict: bool,
        registrations: &str,
        engine: u32,
    ) -> Result<Engine, JsValue> {
        let build = || {
            let builder = CoreEngine::builder(schema)
                .preset(preset(operators)?)
                .max_length(max_length as usize)
                .max_depth(max_depth as usize)
                .mode(if strict { Mode::Strict } else { Mode::Loose });
            #[cfg(all(feature = "eval", not(feature = "regex")))]
            let builder = builder.pattern_matcher(amino_core::types::PatternMatcher(std::sync::Arc::new(pattern_test)));
            #[cfg(feature = "eval")]
            let shared = std::sync::Arc::new(host::Shared::default());
            let (builder, results) = register(
                builder,
                schema,
                self::registrations(registrations)?,
                engine,
                #[cfg(feature = "eval")]
                &shared,
            )?;
            let built = builder.build()?;
            #[cfg(feature = "eval")]
            {
                let s = built.schema();
                let resolved =
                    results.iter().map(|t| s.resolve_type_text(t).map(|e| e.ty)).collect::<Result<Vec<_>, Error>>()?;
                let _ = shared.operators.set(resolved);
                let _ = shared.schema.set(s.clone());
            }
            #[cfg(not(feature = "eval"))]
            let _ = results;
            #[cfg(all(feature = "eval", not(feature = "regex")))]
            for p in built.schema().patterns() {
                if !pattern_check(p.ecma_source()) {
                    return Err(Error::new(
                        amino_core::Code::SchemaValidation,
                        format!("this browser's RegExp cannot compile the pattern '{}'", p.source),
                    ));
                }
            }
            Ok(built)
        };
        build().map(|inner| Engine { inner }).map_err(|e| throw(&e, schema))
    }

    /// Parses and type-checks an expression: `ok\t<type>` or `err\t<code>\t<offset>\t<message>`.
    pub fn check(&self, text: &str) -> String {
        match self.inner.check(text) {
            Ok(c) => format!("ok\t{}", c.type_name),
            Err(e) => encode_error(&e, text),
        }
    }

    /// The engine's schema as schema text (SPEC.md §5.10).
    #[cfg(feature = "eval")]
    pub fn export(&self) -> String {
        self.inner.schema().export()
    }

    /// Parses and type-checks an expression, and returns its result type and checked tree in post-order as
    /// `<type>\t<json>`, where each node is `["literal",value,type]`, `["field",path,type]`,
    /// `["call",name,argumentCount,type]`, `["prefix"|"infix",token,customIndex|null,type]`, or
    /// `["presence",negated]`. Throws an encoded error string.
    #[cfg(feature = "eval")]
    pub fn tree(&self, text: &str) -> Result<String, JsValue> {
        let (nodes, ty) = self.inner.tree(text).map_err(|e| throw(&e, text))?;
        Ok(format!("{ty}\t[{}]", nodes.iter().map(json_tree_node).collect::<Vec<_>>().join(",")))
    }

    /// Validates a JSON array of records once, for evaluation by many rules of this engine. Throws an encoded
    /// error string.
    #[cfg(feature = "eval")]
    pub fn load(&self, records_json: &str) -> Result<Records, JsValue> {
        Ok(Records { inner: self.inner.load(&parse_records(records_json)?) })
    }

    /// Like `load`, for records in the binary form `amino_core::wire` describes. Throws an encoded error string.
    #[cfg(feature = "eval")]
    pub fn load_wire(&self, records: &[u8]) -> Result<Records, JsValue> {
        self.inner.load_wire(records).map(|inner| Records { inner }).map_err(|e| throw(&e, ""))
    }

    /// The names of the schema's top-level fields in the order `load_wire` numbers them, one per line.
    #[cfg(feature = "eval")]
    pub fn fields(&self) -> String {
        let mut out = String::new();
        for f in &self.inner.schema().fields {
            if !out.is_empty() {
                out.push('\n');
            }
            out.push_str(&f.name);
        }
        out
    }

    /// Compiles an expression for evaluation. Throws an encoded error string.
    #[cfg(feature = "eval")]
    pub fn compile(&self, text: &str) -> Result<Rule, JsValue> {
        self.inner.compile(text).map(|inner| Rule { inner }).map_err(|e| throw(&e, text))
    }
}

/// A compiled expression.
#[cfg(feature = "eval")]
#[wasm_bindgen]
pub struct Rule {
    inner: amino_core::Compiled,
}

#[cfg(feature = "eval")]
#[wasm_bindgen]
impl Rule {
    #[wasm_bindgen(getter)]
    pub fn result_type(&self) -> String {
        self.inner.type_name().to_owned()
    }

    /// Returns 1 for each record this rule's engine validated with `Engine.load` that the expression matches, 0
    /// for the others. Throws `type_mismatch` for an expression whose type is not `Bool`.
    pub fn filter_loaded(&self, records: &Records) -> Result<Vec<u8>, JsValue> {
        let flags = self.inner.filter_loaded(&records.inner).map_err(|e| throw(&e, ""))?;
        Ok(flags.into_iter().map(u8::from).collect())
    }

    /// The outcome (SPEC.md §9.7) of an expression of any type for each record this rule's engine validated with
    /// `Engine.load`, as a JSON array.
    pub fn outcomes_loaded(&self, records: &Records) -> Result<String, JsValue> {
        Ok(outcomes_json(&self.inner.outcomes_loaded(&records.inner).map_err(|e| throw(&e, ""))?))
    }
}

/// Records validated by `Engine.load`, bound to that engine.
#[cfg(feature = "eval")]
#[wasm_bindgen]
pub struct Records {
    inner: amino_core::Loaded,
}

#[cfg(feature = "eval")]
#[wasm_bindgen]
impl Records {
    #[wasm_bindgen(getter)]
    pub fn length(&self) -> usize {
        self.inner.len()
    }

    /// What validation reported for the records it did not accept whole (SPEC.md §8.5), as a JSON array of
    /// `[index, report]` pairs, each report `{"warnings":[paths]}` or, for a record strict mode rejected,
    /// `{"code":"record_validation","message":…,"paths":[…]}`; the empty string when every record conformed.
    pub fn issues(&self) -> String {
        let items: Vec<String> = self
            .inner
            .reports()
            .iter()
            .zip(self.inner.rejected_paths())
            .enumerate()
            .filter(|(_, (r, _))| r.as_ref().map_or(true, |w| !w.is_empty()))
            .map(|(i, (r, p))| format!("[{i},{}]", report_json(r, p)))
            .collect();
        if items.is_empty() { String::new() } else { format!("[{}]", items.join(",")) }
    }
}

#[cfg(feature = "eval")]
fn config(msg: &str) -> JsValue {
    JsValue::from_str(&format!("err\tconfig\t\t{msg}"))
}

#[cfg(feature = "eval")]
fn parse_records(records_json: &str) -> Result<Vec<amino_core::record::Json>, JsValue> {
    use amino_core::record::Json;
    match Json::parse(records_json) {
        Ok(Json::Array(records)) => Ok(records),
        Ok(_) => Err(config("records must be a JSON array")),
        Err(e) => Err(config(&e)),
    }
}

#[cfg(feature = "eval")]
fn json_strings(items: &[String]) -> String {
    format!("[{}]", items.iter().map(|w| json_string(w)).collect::<Vec<_>>().join(","))
}

#[cfg(feature = "eval")]
fn report_json(r: &amino_core::Result<Vec<String>>, rejected_paths: &[String]) -> String {
    match r {
        Ok(warnings) => format!("{{\"warnings\":{}}}", json_strings(warnings)),
        Err(e) => format!(
            "{{\"code\":{},\"message\":{},\"paths\":{}}}",
            json_string(e.code.as_str()),
            json_string(&e.message),
            json_strings(rejected_paths)
        ),
    }
}

/// One outcome as JSON: `{"value":…}` with an `Int` written as a string of digits under `"int"`, `{"unknown":true}`,
/// `{"error":message}` (code `evaluation`), or `{"rejected":message}` (code `record_validation`).
#[cfg(feature = "eval")]
fn outcomes_json(outcomes: &[amino_core::Result<amino_core::Outcome>]) -> String {
    use amino_core::Outcome;
    use amino_core::value::Value;
    let items: Vec<String> = outcomes
        .iter()
        .map(|o| match o {
            Ok(Outcome::Value(Value::Bool(b))) => format!("{{\"value\":{b}}}"),
            Ok(Outcome::Value(Value::Int(i))) => format!("{{\"int\":\"{i}\"}}"),
            Ok(Outcome::Value(Value::Float(f))) => format!("{{\"value\":{f}}}"),
            Ok(Outcome::Value(Value::Str(s))) => format!("{{\"value\":{}}}", json_string(s)),
            Ok(Outcome::Value(_)) => unreachable!("SPEC.md §7.6 rejects list and struct results"),
            Ok(Outcome::Unknown) => "{\"unknown\":true}".to_owned(),
            Ok(Outcome::Error(m)) => format!("{{\"error\":{}}}", json_string(m)),
            Err(e) => format!("{{\"rejected\":{}}}", json_string(&e.message)),
        })
        .collect();
    format!("[{}]", items.join(","))
}
