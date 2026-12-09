//! Python bindings for amino-core. The Python package `amino_rs` in `python/` is the public API.

use amino_core::record::Json;
use amino_core::value::Value;
use amino_core::{Compiled, Engine as CoreEngine, Error, Mode, Outcome, Preset};
use pyo3::create_exception;
use pyo3::exceptions::PyException;
use pyo3::prelude::*;
use pyo3::types::{PyBool, PyDict, PyFloat, PyInt, PyList, PyString, PyTuple};

create_exception!(
    _native,
    NativeError,
    PyException,
    "Raised with (code, message, offset); amino_rs re-raises it as AminoError."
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

/// An engine: one schema with its operator preset, limits, and record validation mode.
#[pyclass(frozen, module = "amino_rs._native")]
struct Engine {
    inner: CoreEngine,
}

#[pymethods]
impl Engine {
    #[new]
    #[pyo3(signature = (schema, operators = None, max_length = 10_000, max_depth = 100, strict = false))]
    fn new(
        schema: &Bound<'_, PyString>,
        operators: Option<&Bound<'_, PyAny>>,
        max_length: usize,
        max_depth: usize,
        strict: bool,
    ) -> PyResult<Self> {
        let schema = schema.to_str().map_err(|_| NativeError::new_err(("schema_parse", ILL_FORMED, None::<usize>)))?;
        let preset = match operators {
            None => Preset::standard(),
            Some(o) => match o.extract::<String>() {
                Ok(name) => Preset::named(&name).map_err(|e| native_error(&e, ""))?,
                Err(_) => Preset::list(&o.extract::<Vec<String>>()?).map_err(|e| native_error(&e, ""))?,
            },
        };
        CoreEngine::builder(schema)
            .preset(preset)
            .max_length(max_length)
            .max_depth(max_depth)
            .mode(if strict { Mode::Strict } else { Mode::Loose })
            .build()
            .map(|inner| Engine { inner })
            .map_err(|e| native_error(&e, schema))
    }

    /// Parses and type-checks an expression. Returns `(True, type, None, None)` or `(False, code, message, offset)`.
    fn check(&self, text: &Bound<'_, PyString>) -> (bool, String, Option<String>, Option<usize>) {
        let Ok(text) = text.to_str() else { return (false, "syntax".into(), Some(ILL_FORMED.into()), None) };
        match self.inner.check(text) {
            Ok(c) => (true, c.type_name, None, None),
            Err(e) => (false, e.code.as_str().to_owned(), Some(e.message.clone()), e.char_offset(text)),
        }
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
        let text = text.to_str().map_err(|_| NativeError::new_err(("syntax", ILL_FORMED, None::<usize>)))?;
        self.inner.compile(text).map(|inner| Rule { inner }).map_err(|e| native_error(&e, text))
    }
}

/// A compiled expression.
#[pyclass(frozen, module = "amino_rs._native")]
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
#[pyclass(frozen, module = "amino_rs._native")]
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
    m.add("NativeError", m.py().get_type::<NativeError>())?;
    Ok(())
}
