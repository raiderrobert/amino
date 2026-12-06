//! WebAssembly bindings for amino-core.
//!
//! The TypeScript wrapper in `js/` is the public API. These exports pass results as tab-separated strings,
//! `ok\t<type>` or `err\t<code>\t<offset>\t<message>`, which keeps the generated glue small and needs no
//! JavaScript object construction on the Rust side. Offsets count Unicode scalar values.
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
export function pattern_test(source, value) {
  let re = cache.get(source);
  if (re === undefined) {
    re = new RegExp(source, 'u');
    cache.set(source, re);
  }
  return re.test(value);
}")]
extern "C" {
    fn pattern_test(source: &str, value: &str) -> bool;
}

fn encode_error(e: &Error, text: &str) -> String {
    let offset = e.char_offset(text).map(|o| o.to_string()).unwrap_or_default();
    format!("err\t{}\t{}\t{}", e.code.as_str(), offset, e.message)
}

fn preset(operators: &str) -> Result<Preset, Error> {
    match operators {
        "" | "standard" => Ok(Preset::standard()),
        "minimal" => Ok(Preset::minimal()),
        list => Preset::list(&list.split('\n').filter(|t| !t.is_empty()).collect::<Vec<_>>()),
    }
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
            builder.build()
        };
        build().map(|inner| Engine { inner }).map_err(|e| JsValue::from_str(&encode_error(&e, schema)))
    }

    /// Parses and type-checks an expression: `ok\t<type>` or `err\t<code>\t<offset>\t<message>`.
    pub fn check(&self, text: &str) -> String {
        match self.inner.check(text) {
            Ok(c) => format!("ok\t{}", c.type_name),
            Err(e) => encode_error(&e, text),
        }
    }

    /// Validates a JSON array of records once, for evaluation by many rules. Throws an encoded error string.
    #[cfg(feature = "eval")]
    pub fn load(&self, records_json: &str) -> Result<Records, JsValue> {
        Ok(Records { inner: self.inner.load(&parse_records(records_json)?) })
    }

    /// Compiles an expression for evaluation. Throws an encoded error string.
    #[cfg(feature = "eval")]
    pub fn compile(&self, text: &str) -> Result<Rule, JsValue> {
        self.inner.compile(text).map(|inner| Rule { inner }).map_err(|e| JsValue::from_str(&encode_error(&e, text)))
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

    /// Validates each record of a JSON array and returns 1 where the expression matches, 0 elsewhere.
    pub fn filter(&self, records_json: &str) -> Result<Vec<u8>, JsValue> {
        Ok(self.inner.filter(&parse_records(records_json)?).into_iter().map(u8::from).collect())
    }

    /// Like `filter`, for records validated once by `Engine.load`.
    pub fn filter_loaded(&self, records: &Records) -> Vec<u8> {
        self.inner.filter_loaded(&records.inner).into_iter().map(u8::from).collect()
    }
}

/// Records validated by `Engine.load`.
#[cfg(feature = "eval")]
#[wasm_bindgen]
pub struct Records {
    inner: Vec<Option<amino_core::record::Record>>,
}

#[cfg(feature = "eval")]
#[wasm_bindgen]
impl Records {
    #[wasm_bindgen(getter)]
    pub fn length(&self) -> usize {
        self.inner.len()
    }
}

#[cfg(feature = "eval")]
fn parse_records(records_json: &str) -> Result<Vec<amino_core::record::Json>, JsValue> {
    use amino_core::record::Json;
    match Json::parse(records_json) {
        Ok(Json::Array(records)) => Ok(records),
        Ok(_) => Err(JsValue::from_str("err\tconfig\t\trecords must be a JSON array")),
        Err(e) => Err(JsValue::from_str(&format!("err\tconfig\t\t{e}"))),
    }
}
