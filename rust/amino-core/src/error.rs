//! Error codes from SPEC.md §11 and the error type every fallible operation returns.

use std::fmt;

/// An error code from SPEC.md §11, plus `Config` for errors in the host API itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Code {
    SchemaParse,
    SchemaValidation,
    Syntax,
    LengthExceeded,
    DepthExceeded,
    UnknownField,
    UnknownFunction,
    UnknownOperator,
    TypeMismatch,
    DecisionValidation,
    Evaluation,
    Unsupported,
    OperatorConflict,
    /// A host API error that is not about schema text, expression text, records, or compilation (SPEC.md §11, last paragraph).
    Config,
}

impl Code {
    /// The code as SPEC.md §11 spells it.
    pub fn as_str(self) -> &'static str {
        match self {
            Code::SchemaParse => "schema_parse",
            Code::SchemaValidation => "schema_validation",
            Code::Syntax => "syntax",
            Code::LengthExceeded => "length_exceeded",
            Code::DepthExceeded => "depth_exceeded",
            Code::UnknownField => "unknown_field",
            Code::UnknownFunction => "unknown_function",
            Code::UnknownOperator => "unknown_operator",
            Code::TypeMismatch => "type_mismatch",
            Code::DecisionValidation => "decision_validation",
            Code::Evaluation => "evaluation",
            Code::Unsupported => "unsupported",
            Code::OperatorConflict => "operator_conflict",
            Code::Config => "config",
        }
    }

    /// Every code, in the order of SPEC.md §11 with `Config` last.
    pub const ALL: [Code; 14] = [
        Code::SchemaParse,
        Code::SchemaValidation,
        Code::Syntax,
        Code::LengthExceeded,
        Code::DepthExceeded,
        Code::UnknownField,
        Code::UnknownFunction,
        Code::UnknownOperator,
        Code::TypeMismatch,
        Code::DecisionValidation,
        Code::Evaluation,
        Code::Unsupported,
        Code::OperatorConflict,
        Code::Config,
    ];
}

impl fmt::Display for Code {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// An error with a normative code, a message that is not normative, and an optional byte offset into the text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Error {
    pub code: Code,
    pub message: String,
    pub offset: Option<usize>,
}

impl Error {
    pub fn new(code: Code, message: impl Into<String>) -> Self {
        Error { code, message: message.into(), offset: None }
    }

    pub fn at(code: Code, offset: usize, message: impl Into<String>) -> Self {
        Error { code, message: message.into(), offset: Some(offset) }
    }

    /// The offset counted in Unicode scalar values instead of bytes, for hosts that index strings by code point.
    pub fn char_offset(&self, text: &str) -> Option<usize> {
        self.offset.map(|o| text.get(..o).map_or(o, |p| p.chars().count()))
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.offset {
            Some(o) => write!(f, "{}: {} (at byte {})", self.code, self.message, o),
            None => write!(f, "{}: {}", self.code, self.message),
        }
    }
}

impl std::error::Error for Error {}

pub type Result<T> = std::result::Result<T, Error>;
