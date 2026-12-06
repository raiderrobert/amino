//! WebAssembly bindings for amino-core.
//!
//! The TypeScript wrapper in `js/` is the public API. Validation results pass as tab-separated strings,
//! `ok\t<type>` or `err\t<code>\t<offset>\t<message>`, and evaluation results as small JSON texts, which keeps the
//! generated glue small and needs no JavaScript object construction on the Rust side. Offsets count Unicode scalar
//! values.
//!
//! Three builds come from the features: `full` (default: evaluation, with the `regex` crate for `pattern`),
//! `browser` (`eval` without `regex`: `pattern` is matched by the host's `RegExp`), and `validator` (no features).

use amino_core::{Engine as CoreEngine, Error, Mode, Preset};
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

fn preset(operators: &str) -> Result<Preset, Error> {
    match operators {
        "" | "standard" => Ok(Preset::standard()),
        "minimal" => Ok(Preset::minimal()),
        list => Preset::list(&list.split('\n').filter(|t| !t.is_empty()).collect::<Vec<_>>()),
    }
}

/// The version of SPEC.md the core follows.
#[wasm_bindgen]
pub fn language_version() -> String {
    amino_core::LANGUAGE_VERSION.to_owned()
}

/// An engine: one schema with its operator preset, limits, and record validation mode.
#[wasm_bindgen]
pub struct Engine {
    inner: CoreEngine,
}

#[wasm_bindgen]
impl Engine {
    /// `operators` is `standard`, `minimal`, or operator tokens separated by newlines. Throws an encoded error string.
    #[wasm_bindgen(constructor)]
    pub fn new(
        schema: &str,
        operators: &str,
        max_length: u32,
        max_depth: u32,
        strict: bool,
    ) -> Result<Engine, JsValue> {
        let build = || {
            let builder = CoreEngine::builder(schema)
                .preset(preset(operators)?)
                .max_length(max_length as usize)
                .max_depth(max_depth as usize)
                .mode(if strict { Mode::Strict } else { Mode::Loose });
            #[cfg(all(feature = "eval", not(feature = "regex")))]
            let builder = builder.pattern_matcher(amino_core::types::PatternMatcher(std::sync::Arc::new(pattern_test)));
            let engine = builder.build()?;
            #[cfg(all(feature = "eval", not(feature = "regex")))]
            for p in engine.schema().patterns() {
                if !pattern_check(p.ecma_source()) {
                    return Err(Error::new(
                        amino_core::Code::SchemaValidation,
                        format!("this browser's RegExp cannot compile the pattern '{}'", p.source),
                    ));
                }
            }
            Ok(engine)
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

    /// Validates one record given as JSON text (SPEC.md §8.5). Returns `{"warnings":[paths]}`, or
    /// `{"code":"record_validation","message":…}` for a record strict mode rejects.
    #[cfg(feature = "eval")]
    pub fn validate_record(&self, record_json: &str) -> Result<String, JsValue> {
        let record = amino_core::record::Json::parse(record_json).map_err(|e| config(&e))?;
        Ok(report_json(&self.inner.validate_record(&record).map(|(_, w)| w)))
    }

    /// Validates a JSON array of records once, for evaluation by many rules of this engine. Throws an encoded
    /// error string.
    #[cfg(feature = "eval")]
    pub fn load(&self, records_json: &str) -> Result<Records, JsValue> {
        Ok(Records { inner: self.inner.load(&parse_records(records_json)?) })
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

    /// Validates each record of a JSON array and returns 1 where the expression matches, 0 elsewhere. Throws
    /// `type_mismatch` for an expression whose type is not `Bool`.
    pub fn filter(&self, records_json: &str) -> Result<Vec<u8>, JsValue> {
        let flags = self.inner.filter(&parse_records(records_json)?).map_err(|e| throw(&e, ""))?;
        Ok(flags.into_iter().map(u8::from).collect())
    }

    /// Like `filter`, for records this rule's engine validated with `Engine.load`.
    pub fn filter_loaded(&self, records: &Records) -> Result<Vec<u8>, JsValue> {
        let flags = self.inner.filter_loaded(&records.inner).map_err(|e| throw(&e, ""))?;
        Ok(flags.into_iter().map(u8::from).collect())
    }

    /// Each record's outcome (SPEC.md §9.7), for an expression of any type, as a JSON array.
    pub fn outcomes(&self, records_json: &str) -> Result<String, JsValue> {
        Ok(outcomes_json(&self.inner.outcomes(&parse_records(records_json)?)))
    }

    /// Like `outcomes`, for records this rule's engine validated with `Engine.load`.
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

    /// What validation reported for each record, as a JSON array of the objects `Engine.validate_record` returns.
    pub fn reports(&self) -> String {
        let items: Vec<String> = self.inner.reports().iter().map(report_json).collect();
        format!("[{}]", items.join(","))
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

#[cfg(feature = "eval")]
fn report_json(r: &amino_core::Result<Vec<String>>) -> String {
    match r {
        Ok(warnings) => {
            let paths: Vec<String> = warnings.iter().map(|w| json_string(w)).collect();
            format!("{{\"warnings\":[{}]}}", paths.join(","))
        }
        Err(e) => format!("{{\"code\":{},\"message\":{}}}", json_string(e.code.as_str()), json_string(&e.message)),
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
