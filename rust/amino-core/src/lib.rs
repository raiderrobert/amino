//! Amino's core: a schema processor, expression validator, and evaluator for the Amino language, as defined by
//! `spec/SPEC.md`, the PEG grammars in `spec/grammar/`, and the conformance corpus in `spec/conformance/`.
//!
//! ```
//! use amino_core::{Engine, record::Json};
//!
//! let engine = Engine::new("score: Int\nname: Str?").unwrap();
//! assert_eq!(engine.check("score > 5 and name = 'x'").unwrap().type_name, "Bool");
//! assert_eq!(engine.check("score > 'x'").unwrap_err().code.as_str(), "type_mismatch");
//!
//! let rule = engine.compile("score > 5").unwrap();
//! let record = Json::parse(r#"{"score": 10}"#).unwrap();
//! let (validated, warnings) = engine.validate_record(&record).unwrap();
//! assert!(warnings.is_empty());
//! assert!(rule.matches(&validated).unwrap());
//! ```

pub mod engine;
pub mod error;
#[cfg(feature = "eval")]
pub mod eval;
pub mod expr;
pub mod index;
pub mod iregexp;
#[cfg(feature = "json")]
pub mod json;
pub mod lex;
pub mod literal;
#[cfg(feature = "eval")]
pub mod record;
pub mod schema;
mod stack;
pub mod types;
pub mod value;
#[cfg(feature = "eval")]
pub mod wire;

pub use engine::{Checked, Engine, EngineBuilder, LANGUAGE_VERSION, Mode};
#[cfg(feature = "eval")]
pub use engine::{Compiled, Loaded};
pub use error::{Code, Error, Result};
#[cfg(feature = "eval")]
pub use eval::Outcome;
pub use expr::check::TreeNode;
pub use expr::ops::{Fixity, OperatorDef, Preset};
