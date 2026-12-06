//! The engine (SPEC.md §2.4): one schema with its custom types, operator set, limits, and function implementations.

use std::sync::Arc;

use crate::error::{Code, Error, Result};
use crate::expr::check::Checker;
use crate::expr::ops::{Level, Preset, STANDARD, derive_levels};
use crate::expr::parse::{Node, parse_expression};
use crate::schema::{Schema, check_custom_type_name};
use crate::types::{CustomType, PatternMatcher, Prim, Ty, Validator, builtin_custom_types};

#[cfg(feature = "eval")]
use crate::eval::{Ctx, FunctionImpl, Ir, lower};
#[cfg(feature = "eval")]
use crate::record::{Json, Record};
#[cfg(feature = "eval")]
use crate::value::Value;

/// Default maximum expression length in octets (SPEC.md §6.6).
pub const DEFAULT_MAX_LENGTH: usize = 10_000;
/// Default maximum nesting depth (SPEC.md §6.6).
pub const DEFAULT_MAX_DEPTH: usize = 100;
/// The largest maximum depth a deployer can configure. The spec allows any positive value; this bound keeps the
/// recursive parser within a 1 MiB stack, the WebAssembly default.
pub const MAX_CONFIGURABLE_DEPTH: usize = 1_000;

/// Record validation mode (SPEC.md §8.5).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Strict,
    Loose,
}

struct Inner {
    schema: Schema,
    levels: Vec<Level>,
    preset: Preset,
    max_length: usize,
    max_depth: usize,
    #[cfg_attr(not(feature = "eval"), allow(dead_code))]
    mode: Mode,
    #[cfg(feature = "eval")]
    functions: Vec<Option<FunctionImpl>>,
}

/// An engine. Cloning is cheap; clones share one immutable engine.
#[derive(Clone)]
pub struct Engine(Arc<Inner>);

/// Builds an [`Engine`]. Registrations happen here, before the first expression is parsed (SPEC.md §6.5).
pub struct EngineBuilder {
    schema: String,
    preset: Preset,
    max_length: usize,
    max_depth: usize,
    mode: Mode,
    custom_types: Vec<CustomType>,
    matcher: Option<PatternMatcher>,
    #[cfg(feature = "eval")]
    functions: Vec<(String, FunctionImpl)>,
}

impl EngineBuilder {
    pub fn preset(mut self, preset: Preset) -> Self {
        self.preset = preset;
        self
    }

    pub fn max_length(mut self, n: usize) -> Self {
        self.max_length = n;
        self
    }

    pub fn max_depth(mut self, n: usize) -> Self {
        self.max_depth = n;
        self
    }

    pub fn mode(mut self, mode: Mode) -> Self {
        self.mode = mode;
        self
    }

    /// Registers a custom type (SPEC.md §5.7).
    pub fn custom_type(mut self, name: &str, base: Prim, validator: Validator) -> Result<Self> {
        check_custom_type_name(name, &self.custom_types)?;
        self.custom_types.push(CustomType { name: name.to_owned(), base, validator });
        Ok(self)
    }

    /// Supplies the matcher for `pattern` constraints. Used only by builds without the `regex` feature, such as the
    /// browser's WebAssembly build, which matches with the host's `RegExp`.
    pub fn pattern_matcher(mut self, matcher: PatternMatcher) -> Self {
        self.matcher = Some(matcher);
        self
    }

    /// Supplies the implementation of a function the schema declares (SPEC.md §5.5).
    #[cfg(feature = "eval")]
    pub fn function(mut self, name: &str, f: FunctionImpl) -> Self {
        self.functions.push((name.to_owned(), f));
        self
    }

    pub fn build(self) -> Result<Engine> {
        if self.max_length == 0 || self.max_depth == 0 {
            return Err(Error::new(Code::Config, "limits must be positive"));
        }
        if self.max_depth > MAX_CONFIGURABLE_DEPTH {
            return Err(Error::new(Code::Config, format!("max depth cannot exceed {MAX_CONFIGURABLE_DEPTH}")));
        }
        let schema = Schema::with_matcher(&self.schema, self.custom_types, self.matcher)?;
        #[cfg(feature = "eval")]
        let functions = {
            let mut table: Vec<Option<FunctionImpl>> = vec![None; schema.functions.len()];
            for (name, f) in self.functions {
                match schema.function(&name) {
                    Some((i, _)) => table[i] = Some(f),
                    None => return Err(Error::new(Code::Config, format!("the schema declares no function {name}"))),
                }
            }
            table
        };
        Ok(Engine(Arc::new(Inner {
            schema,
            levels: derive_levels(&STANDARD),
            preset: self.preset,
            max_length: self.max_length,
            max_depth: self.max_depth,
            mode: self.mode,
            #[cfg(feature = "eval")]
            functions,
        })))
    }
}

/// An expression that passed parsing and type checking.
#[derive(Clone, Debug)]
pub struct Checked {
    pub node: Node,
    pub ty: Ty,
    /// The result type as SPEC.md §7.6 reports it.
    pub type_name: String,
}

impl Engine {
    /// An engine with the standard preset, default limits, and loose record validation.
    pub fn new(schema: &str) -> Result<Engine> {
        Engine::builder(schema).build()
    }

    pub fn builder(schema: &str) -> EngineBuilder {
        EngineBuilder {
            schema: schema.to_owned(),
            preset: Preset::standard(),
            max_length: DEFAULT_MAX_LENGTH,
            max_depth: DEFAULT_MAX_DEPTH,
            mode: Mode::Loose,
            custom_types: builtin_custom_types(),
            matcher: None,
            #[cfg(feature = "eval")]
            functions: Vec::new(),
        }
    }

    pub fn schema(&self) -> &Schema {
        &self.0.schema
    }

    /// Parses and type-checks expression text, reporting errors in the order of SPEC.md §7.7.
    pub fn check(&self, text: &str) -> Result<Checked> {
        let inner = &*self.0;
        let node = parse_expression(text, &inner.levels, inner.max_length, inner.max_depth)?;
        let ty = Checker { schema: &inner.schema, preset: inner.preset }.check(&node)?;
        let type_name = inner.schema.type_name(&ty);
        Ok(Checked { node, ty, type_name })
    }

    /// Parses and checks expression text, then lowers it for evaluation.
    #[cfg(feature = "eval")]
    pub fn compile(&self, text: &str) -> Result<Compiled> {
        let checked = self.check(text)?;
        let ir = lower(&self.0.schema, &checked.node);
        Ok(Compiled { engine: self.clone(), ir, type_name: checked.type_name })
    }

    /// Validates a record in the engine's mode (SPEC.md §8.5). Returns the record and the loose-mode warnings.
    #[cfg(feature = "eval")]
    pub fn validate_record(&self, record: &Json) -> Result<(Record, Vec<String>)> {
        if !matches!(record, Json::Object(_)) {
            return Err(Error::new(Code::DecisionValidation, "a record must be an object"));
        }
        let (rec, warnings) = self.0.schema.validate_record(record);
        if self.0.mode == Mode::Strict && !warnings.is_empty() {
            return Err(Error::new(
                Code::DecisionValidation,
                format!("record does not conform: {}", warnings.join(", ")),
            ));
        }
        Ok((rec, warnings))
    }

    /// Validates records once for evaluation by many expressions. A record that fails strict validation is `None`.
    #[cfg(feature = "eval")]
    pub fn load(&self, records: &[Json]) -> Vec<Option<Record>> {
        records.iter().map(|r| self.validate_record(r).ok().map(|(rec, _)| rec)).collect()
    }
}

/// A compiled expression, ready to evaluate against validated records.
#[cfg(feature = "eval")]
#[derive(Clone)]
pub struct Compiled {
    engine: Engine,
    ir: Ir,
    type_name: String,
}

#[cfg(feature = "eval")]
impl Compiled {
    pub fn type_name(&self) -> &str {
        &self.type_name
    }

    /// The expression's value for a validated record: `None` is unknown (SPEC.md §9.1).
    pub fn evaluate(&self, record: &Record) -> Option<Value> {
        let inner = &*self.engine.0;
        let ctx = Ctx { schema: &inner.schema, functions: &inner.functions, errors: Default::default() };
        self.ir.eval(record, &ctx).map(|v| v.into_owned())
    }

    /// Whether the expression evaluates to true for a validated record (SPEC.md §9.8).
    pub fn matches(&self, record: &Record) -> bool {
        let inner = &*self.engine.0;
        let ctx = Ctx { schema: &inner.schema, functions: &inner.functions, errors: Default::default() };
        matches!(self.ir.eval(record, &ctx).as_deref(), Some(Value::Bool(true)))
    }

    /// Validates each record, then reports whether the expression matches it. A record that fails strict
    /// validation does not match.
    pub fn filter(&self, records: &[Json]) -> Vec<bool> {
        records
            .iter()
            .map(|r| match self.engine.validate_record(r) {
                Ok((rec, _)) => self.matches(&rec),
                Err(_) => false,
            })
            .collect()
    }

    /// Reports whether the expression matches each record validated by [`Engine::load`]; `None` never matches.
    pub fn filter_loaded(&self, records: &[Option<Record>]) -> Vec<bool> {
        records.iter().map(|r| r.as_ref().is_some_and(|r| self.matches(r))).collect()
    }
}
