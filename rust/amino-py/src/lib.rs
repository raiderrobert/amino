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

/// Converts a Python value to the JSON data model (SPEC.md §8.1). A bool is never a number.
fn to_json(obj: &Bound<'_, PyAny>) -> PyResult<Json> {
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
    if let Ok(d) = obj.cast::<PyDict>() {
        let mut entries = Vec::with_capacity(d.len());
        for (k, v) in d.iter() {
            let key = k.cast::<PyString>().map_err(|_| config_error("record keys must be strings"))?;
            let key = key.to_str().map_err(|_| config_error(ILL_FORMED))?;
            entries.push((key.to_owned(), to_json(&v)?));
        }
        return Ok(Json::Object(entries));
    }
    if let Ok(l) = obj.cast::<PyList>() {
        return l.iter().map(|v| to_json(&v)).collect::<PyResult<Vec<_>>>().map(Json::Array);
    }
    if let Ok(t) = obj.cast::<PyTuple>() {
        return t.iter().map(|v| to_json(&v)).collect::<PyResult<Vec<_>>>().map(Json::Array);
    }
    Err(config_error(format!("unsupported record value of type {}", obj.get_type().name()?)))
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

    /// Validates records once, for evaluation by many rules.
    fn load(&self, records: &Bound<'_, PyAny>) -> PyResult<Records> {
        let records: Vec<Json> = records.try_iter()?.map(|r| to_json(&r?)).collect::<PyResult<_>>()?;
        Ok(Records { inner: self.inner.load(&records) })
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

    /// Validates each record in the engine's mode and reports whether the expression matches it. Raises
    /// `type_mismatch` for an expression whose type is not `Bool`.
    fn filter(&self, records: &Bound<'_, PyAny>) -> PyResult<Vec<bool>> {
        let flags = if let Ok(loaded) = records.cast::<Records>() {
            self.inner.filter_loaded(&loaded.get().inner)
        } else {
            let records: Vec<Json> = records.try_iter()?.map(|r| to_json(&r?)).collect::<PyResult<_>>()?;
            self.inner.filter(&records)
        };
        flags.map_err(|e| native_error(&e, ""))
    }

    /// The outcome for each record (SPEC.md §9.7): `true`, `false`, `unknown`, `error`, or `rejected` for a record
    /// that strict validation rejected. Raises `type_mismatch` for an expression whose type is not `Bool`.
    fn outcomes(&self, records: &Bound<'_, PyAny>) -> PyResult<Vec<&'static str>> {
        if !self.inner.is_condition() {
            return Err(NativeError::new_err((
                "type_mismatch",
                format!("an expression of type {} cannot match", self.inner.type_name()),
                None::<usize>,
            )));
        }
        let outcomes: Vec<Option<Outcome>> = if let Ok(loaded) = records.cast::<Records>() {
            self.inner.outcomes_loaded(&loaded.get().inner)
        } else {
            let records: Vec<Json> = records.try_iter()?.map(|r| to_json(&r?)).collect::<PyResult<_>>()?;
            self.inner.outcomes(&records).into_iter().map(Result::ok).collect()
        };
        Ok(outcomes
            .into_iter()
            .map(|o| match o {
                Some(Outcome::Value(Value::Bool(true))) => "true",
                Some(Outcome::Value(_)) => "false",
                Some(Outcome::Unknown) => "unknown",
                Some(Outcome::Error(_)) => "error",
                None => "rejected",
            })
            .collect())
    }
}

/// Records validated by `Engine.load`.
#[pyclass(frozen, module = "amino_rs._native")]
struct Records {
    inner: Vec<Option<amino_core::record::Record>>,
}

#[pymethods]
impl Records {
    fn __len__(&self) -> usize {
        self.inner.len()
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
