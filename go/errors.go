package amino

import (
	"fmt"

	"github.com/raiderrobert/amino/go/internal/core"
)

// Code identifies why amino rejected something: one of the error codes of SPEC.md §11, which every host
// implementation reports the same way, plus CodeConfig for mistakes in how the package is called.
type Code string

const (
	CodeSchemaParse      Code = "schema_parse"
	CodeSchemaValidation Code = "schema_validation"
	CodeSyntax           Code = "syntax"
	CodeLengthExceeded   Code = "length_exceeded"
	CodeDepthExceeded    Code = "depth_exceeded"
	CodeUnknownField     Code = "unknown_field"
	CodeUnknownFunction  Code = "unknown_function"
	CodeUnknownOperator  Code = "unknown_operator"
	CodeTypeMismatch     Code = "type_mismatch"
	CodeRecordValidation Code = "record_validation"
	CodeEvaluation       Code = "evaluation"
	CodeUnsupported      Code = "unsupported"
	CodeOperatorConflict Code = "operator_conflict"
	CodeConfig           Code = "config"

	// Deprecated: the code is record_validation, as SPEC.md §11 names it. Use CodeRecordValidation.
	CodeDecisionValidation = CodeRecordValidation
)

// Error is the error amino returns for a problem with schema text, expression text, a record, or how the package
// is called. Use errors.As to inspect Code. An error that is not an *Error means the WebAssembly core itself failed,
// which is a bug in amino; it wraps ErrCoreFailed.
type Error struct {
	Code    Code
	Message string
	// Field is the schema field the error is about, when there is one: the first field strict record validation
	// rejected.
	Field string
	// Offset is the byte offset into the schema or expression text the error is about, or -1 when the error is not
	// about a position in text.
	Offset int
}

func (e *Error) Error() string {
	if e.Field != "" {
		return fmt.Sprintf("%s: %s (field %q)", e.Code, e.Message, e.Field)
	}
	return fmt.Sprintf("%s: %s", e.Code, e.Message)
}

// ErrCoreFailed is wrapped by the error returned when the WebAssembly core fails, such as on a trap. It means a bug
// in amino, not a problem with the input.
var ErrCoreFailed = core.ErrFailed

func newError(code Code, format string, args ...any) *Error {
	return &Error{Code: code, Message: fmt.Sprintf(format, args...), Offset: -1}
}

func fromCore(e *core.Error) *Error {
	return &Error{Code: Code(e.Code), Message: e.Message, Offset: e.Offset}
}

// result turns what a core call returned into one error.
func result(e *core.Error, err error) error {
	if err != nil {
		return err
	}
	if e != nil {
		return fromCore(e)
	}
	return nil
}
