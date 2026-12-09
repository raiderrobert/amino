"""The errors amino raises. Each carries the error code of SPEC.md section 11 when it comes from the core."""


class AminoError(Exception):
    """The base class of every amino error.

    ``code`` is the error code of SPEC.md section 11, such as ``syntax`` or ``unknown_field``, and ``config`` for a
    registration or option the core refuses. Each subclass with a single code sets it when none is given.
    ``offset`` is where in the text the error was found, counted in Unicode scalar values, when the error has a
    position. ``field`` is the field path a decision validation error is about.
    """

    default_code: str | None = None

    def __init__(
        self,
        message: str,
        *,
        field: str | None = None,
        expected: str | None = None,
        got: str | None = None,
        code: str | None = None,
        offset: int | None = None,
    ):
        super().__init__(message)
        self.message = message
        self.field = field
        self.expected = expected
        self.got = got
        self.code = code if code is not None else self.default_code
        self.offset = offset


class SchemaParseError(AminoError):
    default_code = "schema_parse"


class SchemaValidationError(AminoError):
    default_code = "schema_validation"


class RuleParseError(AminoError):
    """An expression the engine rejects: a syntax error, an unknown name, a limit, or a type error."""


class TypeMismatchError(RuleParseError):
    """An expression whose types do not fit (SPEC.md section 7), or a rule whose type cannot match (section 9.8)."""

    default_code = "type_mismatch"


class DecisionValidationError(AminoError):
    default_code = "record_validation"


class RuleEvaluationError(AminoError):
    default_code = "evaluation"


class OperatorConflictError(AminoError):
    default_code = "operator_conflict"


class ConfigError(AminoError, ValueError):
    """An option or registration the core refuses, such as an unknown operator in a preset list.

    A ``ValueError`` too, as invalid options were before the package moved onto the core.
    """

    default_code = "config"


class EngineAlreadyFrozenError(AminoError):
    pass


class UnsupportedExpressionError(AminoError):
    """A backend cannot render part of an expression (SPEC.md section 10.4)."""

    default_code = "unsupported"


_BY_CODE: dict[str, type[AminoError]] = {
    "schema_parse": SchemaParseError,
    "schema_validation": SchemaValidationError,
    "syntax": RuleParseError,
    "unknown_field": RuleParseError,
    "unknown_function": RuleParseError,
    "unknown_operator": RuleParseError,
    "depth_exceeded": RuleParseError,
    "length_exceeded": RuleParseError,
    "type_mismatch": TypeMismatchError,
    "record_validation": DecisionValidationError,
    "evaluation": RuleEvaluationError,
    "operator_conflict": OperatorConflictError,
    "config": ConfigError,
}


def error_for(code: str, message: str, offset: int | None = None) -> AminoError:
    """The error for a code of SPEC.md section 11: the subclass that code belongs to, or AminoError itself."""
    return _BY_CODE.get(code, AminoError)(message, code=code, offset=offset)
