//! Python bindings for amino-core: the native layer of the `amino` package in `python/`, which is the public API.

use std::sync::{Arc, OnceLock};

use amino_core::eval::{FunctionImpl, OperatorImpl};
use amino_core::expr::ops::check_registration;
use amino_core::literal::Lit;
use amino_core::record::Json;
use amino_core::schema::parse::{Decl, FieldDecl, TypeExpr, TypeKind, parse_schema};
use amino_core::schema::{Schema, check_custom_type_name};
use amino_core::types::{CustomType, Elem, Prim, Ty, Validator, builtin_custom_types};
use amino_core::value::Value;
use amino_core::{Compiled, Engine as CoreEngine, Error, Fixity, Mode, OperatorDef, Outcome, Preset, TreeNode};
use pyo3::BoundObject;
use pyo3::create_exception;
use pyo3::exceptions::PyException;
use pyo3::prelude::*;
use pyo3::types::{PyBool, PyDict, PyFloat, PyInt, PyList, PyString, PyTuple};

create_exception!(
    _native,
    NativeError,
    PyException,
    "Raised with (code, message, offset); the amino package re-raises it as an AminoError subclass."
);

fn native_error(e: &Error, text: &str) -> PyErr {
    NativeError::new_err((e.code.as_str(), e.message.clone(), e.char_offset(text)))
}

fn config_error(message: impl Into<String>) -> PyErr {
    NativeError::new_err(("config", message.into(), None::<usize>))
}

const ILL_FORMED: &str = "text contains a lone surrogate, which is not a Unicode scalar value";

/// The deepest nesting of dicts, lists, and tuples a record may have.
const MAX_RECORD_DEPTH: usize = 128;

/// Converts a Python value to the JSON data model (SPEC.md §8.1). A bool is never a number. Nesting is bounded and a
/// container that contains itself is refused, so a hostile record raises an error instead of exhausting the stack.
fn to_json(obj: &Bound<'_, PyAny>) -> PyResult<Json> {
    to_json_at(obj, &mut Vec::new())
}

fn to_json_at(obj: &Bound<'_, PyAny>, path: &mut Vec<usize>) -> PyResult<Json> {
    if obj.is_none() {
        return Ok(Json::Null);
    }
    if let Ok(b) = obj.cast::<PyBool>() {
        return Ok(Json::Bool(b.is_true()));
    }
    if let Ok(i) = obj.cast::<PyInt>() {
        return Ok(match i.extract::<i64>() {
            Ok(v) => Json::int(v),
            Err(_) => Json::Number(amino_core::record::Number {
                exact: None,
                float: i.extract::<f64>().unwrap_or(f64::INFINITY),
            }),
        });
    }
    if let Ok(f) = obj.cast::<PyFloat>() {
        return Ok(Json::float(f.value()));
    }
    if let Ok(s) = obj.cast::<PyString>() {
        return Ok(s.to_str().map_or(Json::NotScalar, |s| Json::Str(s.to_owned())));
    }
    let id = obj.as_ptr() as usize;
    if path.contains(&id) {
        return Err(config_error("a record contains itself"));
    }
    if path.len() >= MAX_RECORD_DEPTH {
        return Err(config_error(format!("a record is nested more than {MAX_RECORD_DEPTH} deep")));
    }
    path.push(id);
    let result = if let Ok(d) = obj.cast::<PyDict>() {
        let mut entries = Vec::with_capacity(d.len());
        for (k, v) in d.iter() {
            let key = k.cast::<PyString>().map_err(|_| config_error("record keys must be strings"))?;
            let key = key.to_str().map_err(|_| config_error(ILL_FORMED))?;
            entries.push((key.to_owned(), to_json_at(&v, path)?));
        }
        Ok(Json::Object(entries))
    } else if let Ok(l) = obj.cast::<PyList>() {
        l.iter().map(|v| to_json_at(&v, path)).collect::<PyResult<Vec<_>>>().map(Json::Array)
    } else if let Ok(t) = obj.cast::<PyTuple>() {
        t.iter().map(|v| to_json_at(&v, path)).collect::<PyResult<Vec<_>>>().map(Json::Array)
    } else {
        Err(config_error(format!("unsupported record value of type {}", obj.get_type().name()?)))
    };
    path.pop();
    result
}

fn records_of(records: &Bound<'_, PyAny>) -> PyResult<Vec<Json>> {
    records.try_iter()?.map(|r| to_json(&r?)).collect()
}

/// What validation reported for one record: `(warnings, None)`, or `(None, (code, message))` for a record strict
/// mode rejected.
type Report = (Option<Vec<String>>, Option<(String, String)>);

fn report(r: &amino_core::Result<Vec<String>>) -> Report {
    match r {
        Ok(w) => (Some(w.clone()), None),
        Err(e) => (None, Some((e.code.as_str().to_owned(), e.message.clone()))),
    }
}

/// One outcome as `(kind, value, message)`: kind is `value`, `unknown`, `error` (code `evaluation`), or `rejected`
/// (code `record_validation`).
type OutcomeTuple = (&'static str, Py<PyAny>, Option<String>);

fn outcome_tuple(py: Python<'_>, o: &amino_core::Result<Outcome>) -> PyResult<OutcomeTuple> {
    Ok(match o {
        Ok(Outcome::Value(v)) => ("value", value_object(py, v)?, None),
        Ok(Outcome::Unknown) => ("unknown", py.None(), None),
        Ok(Outcome::Error(m)) => ("error", py.None(), Some(m.clone())),
        Err(e) => ("rejected", py.None(), Some(e.message.clone())),
    })
}

fn value_object(py: Python<'_>, v: &Value) -> PyResult<Py<PyAny>> {
    Ok(match v {
        Value::Bool(b) => PyBool::new(py, *b).to_owned().into_any().unbind(),
        Value::Int(i) => i.into_pyobject(py)?.into_any().unbind(),
        Value::Float(f) => PyFloat::new(py, *f).into_any().unbind(),
        Value::Str(s) => PyString::new(py, s).into_any().unbind(),
        Value::List(_) | Value::Struct(_) | Value::Incomplete(_) => {
            unreachable!("SPEC.md §7.6 rejects list and struct results")
        }
    })
}

/// A value passed to developer code: a struct becomes a dict with every field, `None` for a missing one, and a list a
/// list. `ty` is the declared type, which names a struct's fields.
fn value_arg(py: Python<'_>, schema: &Schema, v: &Value, ty: Option<&Ty>) -> PyResult<Py<PyAny>> {
    match v {
        Value::Struct(fields) | Value::Incomplete(fields) => {
            let d = PyDict::new(py);
            if let Some(Ty::Struct(s)) = ty {
                for (f, fv) in schema.structs[*s].fields.iter().zip(fields) {
                    let item = match fv {
                        Some(fv) => value_arg(py, schema, fv, Some(&f.ty.ty))?,
                        None => py.None(),
                    };
                    d.set_item(&f.name, item)?;
                }
            }
            Ok(d.into_any().unbind())
        }
        Value::List(items) => {
            let elems: &[Elem] = match ty {
                Some(Ty::List(e)) => e,
                _ => &[],
            };
            let out = PyList::empty(py);
            for it in items {
                match it {
                    Some(x) => out.append(value_arg(py, schema, x, element_type(schema, x, elems))?)?,
                    None => out.append(py.None())?,
                }
            }
            Ok(out.into_any().unbind())
        }
        scalar => value_object(py, scalar),
    }
}

/// The member of a list's element union a converted element came from, as far as its value shows it.
fn element_type<'a>(schema: &Schema, v: &Value, elems: &'a [Elem]) -> Option<&'a Ty> {
    elems.iter().map(|e| &e.ty).find(|t| match (v, t) {
        (Value::Struct(f) | Value::Incomplete(f), Ty::Struct(s)) => schema.structs[*s].fields.len() == f.len(),
        (Value::Struct(_) | Value::Incomplete(_), _) => false,
        (Value::List(_), t) => matches!(t, Ty::List(_)),
        (_, t) => !matches!(t, Ty::List(_) | Ty::Struct(_)),
    })
}

/// Reads what developer code returned as a value of the declared type, without constraints (SPEC.md §9.5 step 6).
/// `None` means it returned `None`.
fn returned(result: &Bound<'_, PyAny>, schema: &Schema, ty: &Ty) -> Result<Option<Value>, String> {
    let json = to_json(result).map_err(|e| e.to_string())?;
    if matches!(json, Json::Null) {
        return Ok(None);
    }
    schema
        .conform_unconstrained(&json, ty)
        .map(Some)
        .ok_or_else(|| format!("returned a value that is not a {}", schema.type_name(ty)))
}

/// What the closures of one engine's registrations need once the engine is built.
#[derive(Default)]
struct Shared {
    schema: OnceLock<Schema>,
    /// Each custom operator's resolved input types and result type, in registration order.
    operators: OnceLock<Vec<(Vec<Ty>, Ty)>>,
}

const NOT_BUILT: &str = "the engine is not built yet";

fn py_validator(f: Py<PyAny>) -> Validator {
    Arc::new(move |v: &Value| {
        Python::attach(|py| {
            let Ok(arg) = value_object(py, v) else { return false };
            f.bind(py).call1((arg,)).and_then(|r| r.is_truthy()).unwrap_or(false)
        })
    })
}

fn py_function(f: Py<PyAny>, shared: Arc<Shared>, name: String) -> FunctionImpl {
    Arc::new(move |args: &[Option<Value>]| {
        Python::attach(|py| {
            let schema = shared.schema.get().ok_or(NOT_BUILT)?;
            let (_, decl) = schema.function(&name).ok_or(NOT_BUILT)?;
            let mut objects = Vec::with_capacity(args.len());
            for (a, p) in args.iter().zip(&decl.params) {
                objects.push(match a {
                    Some(v) => value_arg(py, schema, v, Some(&p.ty.ty)).map_err(|e| e.to_string())?,
                    None => py.None(),
                });
            }
            let args = PyTuple::new(py, objects).map_err(|e| e.to_string())?;
            let result = f.bind(py).call1(args).map_err(|e| e.to_string())?;
            returned(&result, schema, &decl.result.ty)
        })
    })
}

fn py_operator(f: Py<PyAny>, shared: Arc<Shared>, index: usize) -> OperatorImpl {
    Arc::new(move |operands: &[Value]| {
        Python::attach(|py| {
            let schema = shared.schema.get().ok_or(NOT_BUILT)?;
            let (inputs, result) = &shared.operators.get().ok_or(NOT_BUILT)?[index];
            let mut objects = Vec::with_capacity(operands.len());
            for (v, t) in operands.iter().zip(inputs) {
                objects.push(value_arg(py, schema, v, Some(t)).map_err(|e| e.to_string())?);
            }
            let args = PyTuple::new(py, objects).map_err(|e| e.to_string())?;
            let r = f.bind(py).call1(args).map_err(|e| e.to_string())?;
            returned(&r, schema, result)?.ok_or_else(|| "returned None".to_owned())
        })
    })
}

fn fixity(text: &str) -> PyResult<Fixity> {
    Ok(match text {
        "prefix" => Fixity::Prefix,
        "left" => Fixity::InfixLeft,
        "right" => Fixity::InfixRight,
        "none" => Fixity::InfixNone,
        _ => return Err(config_error(format!("unknown fixity {text}; expected prefix, left, right, or none"))),
    })
}

/// A custom operator definition as Python passes it: token, fixity (`prefix`, `left`, `right`, or `none`), binding
/// power, input types, and result type, each type written as in schema text.
type OperatorSpec = (String, String, u32, Vec<String>, String);

fn operator_def((token, fix, binding_power, input_types, result_type): OperatorSpec) -> PyResult<OperatorDef> {
    Ok(OperatorDef { token, fixity: fixity(&fix)?, binding_power, input_types, result_type })
}

fn preset(operators: Option<&Bound<'_, PyAny>>) -> PyResult<Preset> {
    match operators {
        None => Ok(Preset::standard()),
        Some(o) => match o.extract::<String>() {
            Ok(name) => Preset::named(&name).map_err(|e| native_error(&e, "")),
            Err(_) => Preset::list(&o.extract::<Vec<String>>()?).map_err(|e| native_error(&e, "")),
        },
    }
}

fn lit_object(py: Python<'_>, l: &Lit) -> PyResult<Py<PyAny>> {
    Ok(match l {
        Lit::Int(i) => i.into_pyobject(py)?.into_any().unbind(),
        Lit::Float(f) => PyFloat::new(py, *f).into_any().unbind(),
        Lit::Str(s) => PyString::new(py, s).into_any().unbind(),
        Lit::Bool(b) => PyBool::new(py, *b).to_owned().into_any().unbind(),
        Lit::List(items) => {
            let out = PyList::empty(py);
            for it in items {
                out.append(lit_object(py, it)?)?;
            }
            out.into_any().unbind()
        }
    })
}

fn tuple(py: Python<'_>, items: Vec<Py<PyAny>>) -> PyResult<Py<PyAny>> {
    Ok(PyTuple::new(py, items)?.into_any().unbind())
}

fn object<'py, T: IntoPyObject<'py>>(py: Python<'py>, v: T) -> PyResult<Py<PyAny>> {
    v.into_pyobject(py).map(|o| o.into_any().unbind()).map_err(Into::into)
}

/// A type expression as `("name", name, optional)` or `("list", [element types], optional)`.
fn type_object(py: Python<'_>, t: &TypeExpr) -> PyResult<Py<PyAny>> {
    match &t.kind {
        TypeKind::Name(n) => tuple(py, vec![object(py, "name")?, object(py, n)?, object(py, t.optional)?]),
        TypeKind::List(elems) => {
            let items = elems.iter().map(|e| type_object(py, e)).collect::<PyResult<Vec<_>>>()?;
            tuple(py, vec![object(py, "list")?, object(py, items)?, object(py, t.optional)?])
        }
    }
}

fn field_object(py: Python<'_>, f: &FieldDecl) -> PyResult<Py<PyAny>> {
    let constraints = f
        .constraints
        .iter()
        .map(|c| tuple(py, vec![object(py, &c.key)?, lit_object(py, &c.value)?]))
        .collect::<PyResult<Vec<_>>>()?;
    tuple(py, vec![object(py, "field")?, object(py, &f.name)?, type_object(py, &f.ty)?, object(py, constraints)?])
}

fn decl_object(py: Python<'_>, d: &Decl) -> PyResult<Py<PyAny>> {
    match d {
        Decl::Field(f) => field_object(py, f),
        Decl::Struct(s) => {
            let fields = s.fields.iter().map(|f| field_object(py, f)).collect::<PyResult<Vec<_>>>()?;
            tuple(py, vec![object(py, "struct")?, object(py, &s.name)?, object(py, fields)?])
        }
        Decl::Func(f) => {
            let params = f
                .params
                .iter()
                .map(|p| tuple(py, vec![object(py, &p.name)?, type_object(py, &p.ty)?]))
                .collect::<PyResult<Vec<_>>>()?;
            tuple(
                py,
                vec![object(py, "function")?, object(py, &f.name)?, object(py, params)?, type_object(py, &f.result)?],
            )
        }
    }
}

fn tree_node(py: Python<'_>, n: &TreeNode) -> PyResult<Py<PyAny>> {
    match n {
        TreeNode::Literal { value, type_name } => {
            tuple(py, vec![object(py, "literal")?, lit_object(py, value)?, object(py, type_name)?])
        }
        TreeNode::Field { path, type_name } => {
            tuple(py, vec![object(py, "field")?, object(py, path)?, object(py, type_name)?])
        }
        TreeNode::Call { name, args, type_name } => {
            tuple(py, vec![object(py, "call")?, object(py, name)?, object(py, *args)?, object(py, type_name)?])
        }
        TreeNode::Prefix { token, custom, type_name } => {
            tuple(py, vec![object(py, "prefix")?, object(py, token)?, object(py, *custom)?, object(py, type_name)?])
        }
        TreeNode::Infix { token, custom, type_name } => {
            tuple(py, vec![object(py, "infix")?, object(py, token)?, object(py, *custom)?, object(py, type_name)?])
        }
        TreeNode::Presence { negated } => tuple(py, vec![object(py, "presence")?, object(py, *negated)?]),
    }
}

fn text_of<'a>(text: &'a Bound<'_, PyString>, code: &str) -> PyResult<&'a str> {
    text.to_str().map_err(|_| NativeError::new_err((code.to_owned(), ILL_FORMED, None::<usize>)))
}

/// Parses schema text without validating it (SPEC.md §5). Returns its declarations, in order, as tuples:
/// `("field", name, type, [(key, value)])`, `("struct", name, [fields])`, and
/// `("function", name, [(name, type)], result type)`, with each type as `type_object` writes it.
#[pyfunction(name = "parse_schema")]
fn parse_schema_py(py: Python<'_>, text: &Bound<'_, PyString>) -> PyResult<Vec<Py<PyAny>>> {
    let text = text_of(text, "schema_parse")?;
    let decls = parse_schema(text).map_err(|e| native_error(&e, text))?;
    decls.iter().map(|d| decl_object(py, d)).collect()
}

/// Checks a custom type name against SPEC.md §5.7, given the names of the engine's custom types.
#[pyfunction]
fn check_custom_type(name: &str, existing: Vec<String>) -> PyResult<()> {
    let existing: Vec<CustomType> = existing
        .into_iter()
        .map(|name| CustomType { name, base: Prim::Str, validator: Arc::new(|_: &Value| true) })
        .collect();
    check_custom_type_name(name, &existing).map_err(|e| native_error(&e, ""))
}

/// Checks a custom operator definition against the rules of SPEC.md §6.5 that do not need the schema, given the
/// definitions registered before it.
#[pyfunction]
fn check_operator(definition: OperatorSpec, earlier: Vec<OperatorSpec>) -> PyResult<()> {
    let def = operator_def(definition)?;
    let earlier = earlier.into_iter().map(operator_def).collect::<PyResult<Vec<_>>>()?;
    check_registration(&def, &earlier).map_err(|e| native_error(&e, ""))
}

/// Whether a value conforms to one of the built-in custom types (SPEC.md §5.7).
#[pyfunction]
fn builtin_type_accepts(name: &str, value: &Bound<'_, PyAny>) -> bool {
    let Some(s) = value.cast::<PyString>().ok().and_then(|s| s.to_str().ok().map(str::to_owned)) else { return false };
    builtin_custom_types().iter().any(|c| c.name == name && (c.validator)(&Value::Str(s.clone())))
}

/// An engine: one schema with its operator preset, limits, record validation mode, and registrations.
#[pyclass(frozen, module = "amino._native")]
struct Engine {
    inner: CoreEngine,
}

#[pymethods]
impl Engine {
    /// `types` are `(name, base, validator)`; `custom_operators` are an `OperatorSpec` and an implementation or
    /// `None`; `functions` maps names to implementations, and names the schema does not declare are left out.
    #[new]
    #[pyo3(signature = (
        schema, operators = None, max_length = 10_000, max_depth = 100, strict = false,
        types = Vec::new(), custom_operators = Vec::new(), functions = None,
    ))]
    #[allow(clippy::too_many_arguments)]
    fn new(
        schema: &Bound<'_, PyString>,
        operators: Option<&Bound<'_, PyAny>>,
        max_length: usize,
        max_depth: usize,
        strict: bool,
        types: Vec<(String, String, Py<PyAny>)>,
        custom_operators: Vec<(OperatorSpec, Option<Py<PyAny>>)>,
        functions: Option<&Bound<'_, PyDict>>,
    ) -> PyResult<Self> {
        let schema = text_of(schema, "schema_parse")?;
        let shared = Arc::new(Shared::default());
        let mut b = CoreEngine::builder(schema)
            .preset(preset(operators)?)
            .max_length(max_length)
            .max_depth(max_depth)
            .mode(if strict { Mode::Strict } else { Mode::Loose });
        for (name, base, validator) in types {
            let base = Prim::from_name(&base)
                .ok_or_else(|| config_error(format!("the base type of {name} must be Int, Float, Str, or Bool")))?;
            b = b.custom_type(&name, base, py_validator(validator)).map_err(|e| native_error(&e, ""))?;
        }
        let mut signatures = Vec::with_capacity(custom_operators.len());
        for (index, (spec, implementation)) in custom_operators.into_iter().enumerate() {
            let def = operator_def(spec)?;
            signatures.push((def.input_types.clone(), def.result_type.clone()));
            b = match implementation {
                Some(f) => b.operator_with(def, py_operator(f, shared.clone(), index)),
                None => b.operator(def),
            }
            .map_err(|e| native_error(&e, ""))?;
        }
        if let Some(functions) = functions {
            let declared: Vec<String> = parse_schema(schema)
                .map(|decls| {
                    decls
                        .into_iter()
                        .filter_map(|d| match d {
                            Decl::Func(f) => Some(f.name),
                            _ => None,
                        })
                        .collect()
                })
                .unwrap_or_default();
            for (k, v) in functions.iter() {
                let name: String = k.extract()?;
                if declared.contains(&name) {
                    b = b.function(&name, py_function(v.unbind(), shared.clone(), name.clone()));
                }
            }
        }
        let inner = b.build().map_err(|e| native_error(&e, schema))?;
        let built = inner.schema();
        let resolved = signatures
            .iter()
            .map(|(inputs, result)| {
                let inputs: amino_core::Result<Vec<Ty>> =
                    inputs.iter().map(|t| built.resolve_type_text(t).map(|e| e.ty)).collect();
                Ok((inputs?, built.resolve_type_text(result)?.ty))
            })
            .collect::<amino_core::Result<Vec<_>>>()
            .map_err(|e| native_error(&e, ""))?;
        let _ = shared.operators.set(resolved);
        let _ = shared.schema.set(built.clone());
        Ok(Engine { inner })
    }

    /// Parses and type-checks an expression. Returns `(True, type, None, None)` or `(False, code, message, offset)`.
    fn check(&self, text: &Bound<'_, PyString>) -> (bool, String, Option<String>, Option<usize>) {
        let Ok(text) = text.to_str() else { return (false, "syntax".into(), Some(ILL_FORMED.into()), None) };
        match self.inner.check(text) {
            Ok(c) => (true, c.type_name, None, None),
            Err(e) => (false, e.code.as_str().to_owned(), Some(e.message.clone()), e.char_offset(text)),
        }
    }

    /// Parses and type-checks an expression, and returns its checked tree in post-order with its result type. Each
    /// node is a tuple: `("literal", value, type)`, `("field", path, type)`, `("call", name, argument count, type)`,
    /// `("prefix", token, custom index or None, type)`, `("infix", token, custom index or None, type)`, or
    /// `("presence", negated)`.
    fn tree(&self, py: Python<'_>, text: &Bound<'_, PyString>) -> PyResult<(Vec<Py<PyAny>>, String)> {
        let text = text_of(text, "syntax")?;
        let (nodes, ty) = self.inner.tree(text).map_err(|e| native_error(&e, text))?;
        Ok((nodes.iter().map(|n| tree_node(py, n)).collect::<PyResult<_>>()?, ty))
    }

    /// Schema text that denotes the engine's schema (SPEC.md §5.10).
    fn export(&self) -> String {
        self.inner.schema().export()
    }

    /// Validates records once, for evaluation by many rules of this engine.
    fn load(&self, records: &Bound<'_, PyAny>) -> PyResult<Records> {
        Ok(Records { inner: self.inner.load(&records_of(records)?) })
    }

    /// Validates one record in the engine's mode (SPEC.md §8.5).
    fn validate_record(&self, record: &Bound<'_, PyAny>) -> PyResult<Report> {
        Ok(report(&self.inner.validate_record(&to_json(record)?).map(|(_, w)| w)))
    }

    /// Compiles an expression for evaluation.
    fn compile(&self, text: &Bound<'_, PyString>) -> PyResult<Rule> {
        let text = text_of(text, "syntax")?;
        self.inner.compile(text).map(|inner| Rule { inner }).map_err(|e| native_error(&e, text))
    }
}

/// A compiled expression.
#[pyclass(frozen, module = "amino._native")]
struct Rule {
    inner: Compiled,
}

#[pymethods]
impl Rule {
    #[getter]
    fn result_type(&self) -> &str {
        self.inner.type_name()
    }

    /// Validates each record in the engine's mode, or takes records from `Engine.load`, and reports whether the
    /// expression matches it. Raises `type_mismatch` for an expression whose type is not `Bool`, and `config` for
    /// records another engine loaded.
    fn filter(&self, records: &Bound<'_, PyAny>) -> PyResult<Vec<bool>> {
        let flags = if let Ok(loaded) = records.cast::<Records>() {
            self.inner.filter_loaded(&loaded.get().inner)
        } else {
            self.inner.filter(&records_of(records)?)
        };
        flags.map_err(|e| native_error(&e, ""))
    }

    /// Each record's outcome (SPEC.md §9.7), for an expression of any type, as `(kind, value, message)`.
    fn outcomes(&self, py: Python<'_>, records: &Bound<'_, PyAny>) -> PyResult<Vec<OutcomeTuple>> {
        let outcomes = if let Ok(loaded) = records.cast::<Records>() {
            self.inner.outcomes_loaded(&loaded.get().inner).map_err(|e| native_error(&e, ""))?
        } else {
            self.inner.outcomes(&records_of(records)?)
        };
        outcomes.iter().map(|o| outcome_tuple(py, o)).collect()
    }
}

/// Records validated by `Engine.load`, bound to that engine.
#[pyclass(frozen, module = "amino._native")]
struct Records {
    inner: amino_core::Loaded,
}

#[pymethods]
impl Records {
    fn __len__(&self) -> usize {
        self.inner.len()
    }

    /// What validation reported for each record.
    fn reports(&self) -> Vec<Report> {
        self.inner.reports().iter().map(report).collect()
    }
}

#[pymodule]
fn _native(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add("LANGUAGE_VERSION", amino_core::LANGUAGE_VERSION)?;
    m.add_class::<Engine>()?;
    m.add_class::<Rule>()?;
    m.add_class::<Records>()?;
    m.add_function(wrap_pyfunction!(parse_schema_py, m)?)?;
    m.add_function(wrap_pyfunction!(check_custom_type, m)?)?;
    m.add_function(wrap_pyfunction!(check_operator, m)?)?;
    m.add_function(wrap_pyfunction!(builtin_type_accepts, m)?)?;
    m.add("NativeError", m.py().get_type::<NativeError>())?;
    Ok(())
}
