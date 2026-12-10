//! The engine (SPEC.md §2.4): one schema with its custom types, operator set, limits, and implementations.

use std::sync::Arc;

use crate::error::{Code, Error, Result};
use crate::expr::check::{Checker, CustomSignature, TreeNode, tree_nodes};
use crate::expr::ops::{OperatorDef, OperatorSet, Preset, check_registration, operator_set};
use crate::expr::parse::{Node, parse_expression};
use crate::schema::{Schema, check_custom_type_name};
use crate::types::{CustomType, PatternMatcher, Prim, Ty, Validator, builtin_custom_types};

#[cfg(feature = "eval")]
use crate::eval::{Ctx, FunctionImpl, Ir, OperatorImpl, Outcome, is_bool, lower};
#[cfg(feature = "eval")]
use crate::record::{Json, Record};
#[cfg(feature = "eval")]
use crate::value::Value;

/// The version of SPEC.md this implementation follows (SPEC.md §3.5).
pub const LANGUAGE_VERSION: &str = "0.2";
/// Default maximum expression length in octets (SPEC.md §6.6).
pub const DEFAULT_MAX_LENGTH: usize = 10_000;
/// Default maximum nesting depth (SPEC.md §6.6).
pub const DEFAULT_MAX_DEPTH: usize = 100;
/// The largest maximum depth a deployer can configure (SPEC.md §6.6 allows refusing more than 1,000). On
/// WebAssembly the engine's call stack, not the core, bounds recursion; V8 overflows it at about 870 levels of
/// parentheses when its code is fully optimized, and an overflow leaves the instance unusable, so the WebAssembly
/// builds stop at 250, a margin of more than three.
#[cfg(not(target_family = "wasm"))]
pub const MAX_CONFIGURABLE_DEPTH: usize = 1_000;
/// The largest maximum depth a deployer can configure on WebAssembly; see the native constant.
#[cfg(target_family = "wasm")]
pub const MAX_CONFIGURABLE_DEPTH: usize = 250;
/// On WebAssembly, how much nesting the engine's call stack holds, counted as levels of nesting times precedence
/// levels: parsing passes through every precedence level once for the whole expression and again for each level of
/// nesting, and checking, lowering, and evaluating recurse through the operators applied, at most one per level and
/// with frames about half as large. An engine with `n` precedence levels, its distinct binding powers, takes about
/// `3n + 2` of these units for the whole expression and for each level of nesting. In V8 and in wazero, with the
/// 1 MiB stack the builds have, the worst expression shapes overflowed at about 8,500 units; this is about 70% of
/// that. The standard operator set, with 4 levels, fits a maximum depth of 250, and the builds support 19 distinct
/// binding powers, which fit the default maximum depth of 100 (SPEC.md §6.6).
#[cfg(target_family = "wasm")]
pub const WASM_NESTING_BUDGET: usize = 6_000;
/// The largest maximum length a deployer can configure (SPEC.md §6.6 allows refusing more than 1,000,000).
pub const MAX_CONFIGURABLE_LENGTH: usize = 1_000_000;

static NEXT_ENGINE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

/// Record validation mode (SPEC.md §8.5). The default is loose.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    Strict,
    #[default]
    Loose,
}

#[cfg(not(feature = "eval"))]
type OperatorImpl = ();

struct Inner {
    #[cfg_attr(not(feature = "eval"), allow(dead_code))]
    id: u64,
    schema: Schema,
    ops: OperatorSet,
    preset: Preset,
    max_length: usize,
    max_depth: usize,
    #[cfg_attr(not(feature = "eval"), allow(dead_code))]
    mode: Mode,
    signatures: Vec<CustomSignature>,
    #[cfg(feature = "eval")]
    operators: Vec<(CustomSignature, Option<OperatorImpl>)>,
    #[cfg(feature = "eval")]
    functions: Vec<Option<FunctionImpl>>,
}

/// An engine. Cloning is cheap; clones share one immutable engine.
#[derive(Clone)]
pub struct Engine(Arc<Inner>);

/// Builds an [`Engine`]. Every registration happens here, before the first expression is parsed (SPEC.md §6.5).
pub struct EngineBuilder {
    schema: String,
    preset: Preset,
    max_length: usize,
    max_depth: usize,
    mode: Mode,
    custom_types: Vec<CustomType>,
    matcher: Option<PatternMatcher>,
    operators: Vec<(OperatorDef, Option<OperatorImpl>)>,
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

    /// Registers a custom operator (SPEC.md §6.5), with no implementation. Reports `operator_conflict` for a
    /// registration §6.5 forbids.
    pub fn operator(mut self, def: OperatorDef) -> Result<Self> {
        let earlier: Vec<OperatorDef> = self.operators.iter().map(|(d, _)| d.clone()).collect();
        check_registration(&def, &earlier)?;
        self.operators.push((def, None));
        Ok(self)
    }

    /// Registers a custom operator with its implementation (SPEC.md §6.5, §9.6).
    #[cfg(feature = "eval")]
    pub fn operator_with(self, def: OperatorDef, implementation: OperatorImpl) -> Result<Self> {
        let mut b = self.operator(def)?;
        if let Some(last) = b.operators.last_mut() {
            last.1 = Some(implementation);
        }
        Ok(b)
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
        if self.max_depth > MAX_CONFIGURABLE_DEPTH || self.max_length > MAX_CONFIGURABLE_LENGTH {
            return Err(Error::new(
                Code::Config,
                format!(
                    "the maximum depth cannot exceed {MAX_CONFIGURABLE_DEPTH} or the maximum length {MAX_CONFIGURABLE_LENGTH}"
                ),
            ));
        }
        let schema = Schema::with_matcher(&self.schema, self.custom_types, self.matcher)?;
        let defs: Vec<OperatorDef> = self.operators.iter().map(|(d, _)| d.clone()).collect();
        let ops = operator_set(&defs);
        #[cfg(target_family = "wasm")]
        nesting_check(self.max_depth, ops.levels.len(), WASM_NESTING_BUDGET)?;
        let mut signatures: Vec<CustomSignature> = Vec::with_capacity(defs.len());
        for d in &defs {
            let inputs = d
                .input_types
                .iter()
                .map(|t| schema.resolve_type_text(t).map(|e| e.ty))
                .collect::<Result<Vec<Ty>>>()
                .map_err(|e| Error::new(Code::Config, format!("operator \"{}\": {}", d.token, e.message)))?;
            let result = schema
                .resolve_type_text(&d.result_type)
                .map_err(|e| Error::new(Code::Config, format!("operator \"{}\": {}", d.token, e.message)))?
                .ty;
            if defs.iter().zip(&signatures).any(|(e, sig)| {
                e.token == d.token && e.fixity.is_prefix() == d.fixity.is_prefix() && sig.inputs == inputs
            }) {
                return Err(Error::new(
                    Code::OperatorConflict,
                    format!("\"{}\" is already registered for these input types", d.token),
                ));
            }
            signatures.push(CustomSignature { inputs, result });
        }
        #[cfg(feature = "eval")]
        let operators =
            signatures.iter().cloned().zip(self.operators.into_iter().map(|(_, imp)| imp)).collect::<Vec<_>>();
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
            id: NEXT_ENGINE.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            schema,
            ops,
            preset: self.preset,
            max_length: self.max_length,
            max_depth: self.max_depth,
            mode: self.mode,
            signatures,
            #[cfg(feature = "eval")]
            operators,
            #[cfg(feature = "eval")]
            functions,
        })))
    }
}

/// Refuses, with `config`, an operator set with more distinct binding powers than fit the default maximum depth in
/// `budget` units of stack, and a maximum depth that does not fit it, counted as `WASM_NESTING_BUDGET` counts them:
/// `3 * levels + 2` for the whole expression and for each level of nesting. Every operator set it accepts fits the
/// default maximum depth, which SPEC.md §6.6 requires of every operator set a host accepts.
fn nesting_check(max_depth: usize, levels: usize, budget: usize) -> Result<()> {
    let units = 3 * levels + 2;
    let most_levels = (budget / (DEFAULT_MAX_DEPTH + 1)).saturating_sub(2) / 3;
    if levels > most_levels {
        return Err(Error::new(
            Code::Config,
            format!(
                "the operators have {levels} distinct binding powers, and this build supports at most {most_levels} \
                 (SPEC.md §6.6): register custom operators at fewer binding powers"
            ),
        ));
    }
    if (max_depth.saturating_add(1)).saturating_mul(units) > budget {
        return Err(Error::new(
            Code::Config,
            format!(
                "with {levels} distinct binding powers, this build supports a maximum depth of at most {}",
                budget / units - 1
            ),
        ));
    }
    Ok(())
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
            operators: Vec::new(),
            #[cfg(feature = "eval")]
            functions: Vec::new(),
        }
    }

    /// An engine from schema text given as bytes, which must be UTF-8 (SPEC.md §4.1).
    pub fn builder_from_bytes(schema: &[u8]) -> Result<EngineBuilder> {
        std::str::from_utf8(schema)
            .map(Engine::builder)
            .map_err(|e| Error::at(Code::SchemaParse, e.valid_up_to(), "schema text is not valid UTF-8"))
    }

    pub fn schema(&self) -> &Schema {
        &self.0.schema
    }

    /// Refuses the engine, with `config`, when its maximum depth through its precedence levels needs more than
    /// `budget` units of stack, counted as `WASM_NESTING_BUDGET` counts them. For a host whose stack is smaller
    /// than the WebAssembly builds assume, such as a WebAssembly runtime that interprets with a fixed number of
    /// call frames.
    pub fn check_nesting_budget(&self, budget: usize) -> Result<()> {
        nesting_check(self.0.max_depth, self.0.ops.levels.len(), budget)
    }

    fn checker(&self) -> Checker<'_> {
        let inner = &*self.0;
        Checker {
            schema: &inner.schema,
            preset: inner.preset,
            ops: &inner.ops,
            customs: &inner.signatures,
            selections: Default::default(),
        }
    }

    /// Parses and type-checks expression text, then lists the checked tree in post-order with each node's static
    /// type and selected operator definition (see [`TreeNode`]). Returns the nodes and the result type name. Hosts
    /// that compile expressions themselves, such as SQL targets, read this tree.
    pub fn tree(&self, text: &str) -> Result<(Vec<TreeNode>, String)> {
        let inner = &*self.0;
        let node = parse_expression(text, &inner.ops, inner.max_length, inner.max_depth)?;
        let checker = self.checker();
        let ty = checker.check(&node)?;
        let nodes = tree_nodes(&inner.schema, &inner.ops, &inner.signatures, &node, &checker.selections.take());
        Ok((nodes, inner.schema.type_name(&ty)))
    }

    /// Parses and type-checks expression text, reporting errors in the order of SPEC.md §7.7.
    pub fn check(&self, text: &str) -> Result<Checked> {
        let inner = &*self.0;
        let node = parse_expression(text, &inner.ops, inner.max_length, inner.max_depth)?;
        let ty = self.checker().check(&node)?;
        let type_name = inner.schema.type_name(&ty);
        Ok(Checked { node, ty, type_name })
    }

    /// Like [`Engine::check`], for text given as bytes, which must be UTF-8 (SPEC.md §4.1, §7.7 step 1).
    pub fn check_bytes(&self, text: &[u8]) -> Result<Checked> {
        match std::str::from_utf8(text) {
            Ok(t) => self.check(t),
            Err(e) => Err(Error::at(Code::Syntax, e.valid_up_to(), "expression text is not valid UTF-8")),
        }
    }

    /// Parses and checks expression text, then lowers it for evaluation.
    #[cfg(feature = "eval")]
    pub fn compile(&self, text: &str) -> Result<Compiled> {
        let inner = &*self.0;
        let node = parse_expression(text, &inner.ops, inner.max_length, inner.max_depth)?;
        let checker = self.checker();
        let ty = checker.check(&node)?;
        let selections = checker.selections.take();
        let ir = lower(&inner.schema, &node, &mut selections.into_iter());
        let condition = is_bool(&ty);
        Ok(Compiled { engine: self.clone(), ir, type_name: inner.schema.type_name(&ty), condition })
    }

    /// Validates a record in the engine's mode (SPEC.md §8.5). Returns the record, bound to this engine, and the
    /// paths loose mode made missing, each a warning with the code `record_validation`. In strict mode a record that
    /// does not conform is an error with that code.
    #[cfg(feature = "eval")]
    pub fn validate_record(&self, record: &Json) -> Result<(Record, Vec<String>)> {
        let (result, paths) = self.validate_with_paths(record);
        result.map(|r| (r, paths))
    }

    /// Validates a record, and returns the field paths that do not conform beside the result: the paths loose mode
    /// made missing, or the paths that made strict mode reject the record.
    #[cfg(feature = "eval")]
    fn validate_with_paths(&self, record: &Json) -> (Result<Record>, Vec<String>) {
        if !matches!(record, Json::Object(_)) {
            return (Err(Error::new(Code::RecordValidation, "a record must be an object")), Vec::new());
        }
        self.bind(self.0.schema.validate_fields(record))
    }

    /// A record from its validated fields and the paths that did not conform, in the engine's mode.
    #[cfg(feature = "eval")]
    fn bind(&self, (fields, paths): (Vec<Option<Value>>, Vec<String>)) -> (Result<Record>, Vec<String>) {
        if self.0.mode == Mode::Strict && !paths.is_empty() {
            let message = format!("record does not conform: {}", paths.join(", "));
            return (Err(Error::new(Code::RecordValidation, message)), paths);
        }
        (Ok(Record { engine: self.0.id, fields }), paths)
    }

    /// Validates records once, for evaluation by many expressions of this engine.
    #[cfg(feature = "eval")]
    pub fn load(&self, records: &[Json]) -> Loaded {
        let mut out = Loaded::new(self.0.id, records.len());
        for r in records {
            out.push(self.validate_with_paths(r));
        }
        out
    }

    /// Like [`Engine::load`], for records in the binary form [`crate::wire`] describes: a `u32` count of records,
    /// each a value or the declared fields of an object by position in this engine's schema. Reports `config` for
    /// input that is not in that form.
    #[cfg(feature = "eval")]
    pub fn load_wire(&self, data: &[u8]) -> Result<Loaded> {
        let malformed = |m: String| Error::new(Code::Config, m);
        let mut reader = crate::wire::Reader::new(data);
        let n = reader.u32().map_err(malformed)? as usize;
        let layout = self.0.schema.layout();
        let mut out = Loaded::new(self.0.id, n.min(data.len()));
        let mut slots = Vec::with_capacity(layout.width);
        for _ in 0..n {
            let validated = match reader.record(&layout, &mut slots).map_err(malformed)? {
                Some(record) => self.validate_with_paths(&record),
                None => self.bind(self.0.schema.validate_slots(&layout, &mut slots)),
            };
            out.push(validated);
        }
        if !reader.rest().is_empty() {
            return Err(malformed("malformed value".to_owned()));
        }
        Ok(out)
    }

    #[cfg(feature = "eval")]
    fn owns(&self, engine: u64) -> Result<()> {
        if engine == self.0.id {
            Ok(())
        } else {
            Err(Error::new(Code::Config, "the records were validated by another engine"))
        }
    }
}

/// Records validated once by [`Engine::load`], bound to that engine.
#[cfg(feature = "eval")]
#[derive(Clone, Debug)]
pub struct Loaded {
    engine: u64,
    records: Vec<Option<Record>>,
    reports: Vec<Result<Vec<String>>>,
    rejected_paths: Vec<Vec<String>>,
}

#[cfg(feature = "eval")]
impl Loaded {
    fn new(engine: u64, capacity: usize) -> Loaded {
        Loaded {
            engine,
            records: Vec::with_capacity(capacity),
            reports: Vec::with_capacity(capacity),
            rejected_paths: Vec::with_capacity(capacity),
        }
    }

    fn push(&mut self, validated: (Result<Record>, Vec<String>)) {
        match validated {
            (Ok(rec), warnings) => {
                self.records.push(Some(rec));
                self.reports.push(Ok(warnings));
                self.rejected_paths.push(Vec::new());
            }
            (Err(e), paths) => {
                self.records.push(None);
                self.reports.push(Err(e));
                self.rejected_paths.push(paths);
            }
        }
    }

    pub fn len(&self) -> usize {
        self.records.len()
    }

    pub fn is_empty(&self) -> bool {
        self.records.is_empty()
    }

    /// What validation reported for each record (SPEC.md §8.5): the paths loose mode made missing, each a warning
    /// with the code `record_validation`, or the `record_validation` error strict mode rejected it with.
    pub fn reports(&self) -> &[Result<Vec<String>>] {
        &self.reports
    }

    /// For each record strict mode rejected, the field paths that did not conform, in schema order; empty for the
    /// others, and for a record that is not an object.
    pub fn rejected_paths(&self) -> &[Vec<String>] {
        &self.rejected_paths
    }
}

/// A compiled expression, ready to evaluate against validated records.
#[cfg(feature = "eval")]
#[derive(Clone)]
pub struct Compiled {
    engine: Engine,
    ir: Ir,
    type_name: String,
    condition: bool,
}

#[cfg(feature = "eval")]
impl Compiled {
    pub fn type_name(&self) -> &str {
        &self.type_name
    }

    /// Whether the expression's type is `Bool`, so that it can match (SPEC.md §9.8).
    pub fn is_condition(&self) -> bool {
        self.condition
    }

    fn require_condition(&self) -> Result<()> {
        if self.condition {
            Ok(())
        } else {
            Err(Error::new(Code::TypeMismatch, format!("an expression of type {} cannot match", self.type_name)))
        }
    }

    /// The expression's outcome for a record this engine validated (SPEC.md §9.1, §9.7). A record validated by
    /// another engine is an error.
    pub fn outcome(&self, record: &Record) -> Result<Outcome> {
        self.engine.owns(record.engine)?;
        Ok(self.eval(record))
    }

    fn eval(&self, record: &Record) -> Outcome {
        let inner = &*self.engine.0;
        let ctx = Ctx {
            schema: &inner.schema,
            functions: &inner.functions,
            operators: &inner.operators,
            error: Default::default(),
        };
        self.ir.outcome(record, &ctx)
    }

    /// Whether the expression matches a validated record: its outcome is true (SPEC.md §9.8). Reports
    /// `type_mismatch` for an expression whose type is not `Bool`.
    pub fn matches(&self, record: &Record) -> Result<bool> {
        self.require_condition()?;
        Ok(self.outcome(record)?.is_true())
    }

    /// Validates each record, then reports its outcome, for an expression of any type. A record that fails strict
    /// validation reports its `record_validation` error instead.
    pub fn outcomes(&self, records: &[Json]) -> Vec<Result<Outcome>> {
        records.iter().map(|r| self.engine.validate_record(r).map(|(rec, _)| self.eval(&rec))).collect()
    }

    /// Validates each record, then reports whether the expression matches it. A record that fails strict
    /// validation does not match. Reports `type_mismatch` for an expression whose type is not `Bool`.
    pub fn filter(&self, records: &[Json]) -> Result<Vec<bool>> {
        self.require_condition()?;
        Ok(self.outcomes(records).into_iter().map(|o| o.is_ok_and(|o| o.is_true())).collect())
    }

    /// Like [`Compiled::filter`], for records this engine validated with [`Engine::load`].
    pub fn filter_loaded(&self, records: &Loaded) -> Result<Vec<bool>> {
        self.require_condition()?;
        self.engine.owns(records.engine)?;
        Ok(records.records.iter().map(|r| r.as_ref().is_some_and(|r| self.eval(r).is_true())).collect())
    }

    /// Like [`Compiled::outcomes`], for records this engine validated with [`Engine::load`].
    pub fn outcomes_loaded(&self, records: &Loaded) -> Result<Vec<Result<Outcome>>> {
        self.engine.owns(records.engine)?;
        Ok(records
            .records
            .iter()
            .zip(&records.reports)
            .map(|(r, report)| match (r, report) {
                (Some(r), _) => Ok(self.eval(r)),
                (None, Err(e)) => Err(e.clone()),
                (None, Ok(_)) => unreachable!("a record without a value has an error"),
            })
            .collect())
    }
}
