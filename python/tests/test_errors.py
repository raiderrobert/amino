# tests/test_errors.py
import pytest

import amino
from amino.errors import (
    AminoError,
    ConfigError,
    DecisionValidationError,
    EngineAlreadyFrozenError,
    OperatorConflictError,
    RuleEvaluationError,
    RuleParseError,
    SchemaParseError,
    SchemaValidationError,
    TypeMismatchError,
    UnsupportedExpressionError,
)


def test_all_are_amino_errors():
    for cls in [
        SchemaParseError,
        SchemaValidationError,
        RuleParseError,
        TypeMismatchError,
        DecisionValidationError,
        RuleEvaluationError,
        OperatorConflictError,
        EngineAlreadyFrozenError,
    ]:
        assert issubclass(cls, AminoError)


def test_structured_fields():
    err = SchemaParseError("bad syntax", field="age", expected="Int", got="Str")
    assert err.message == "bad syntax"
    assert err.field == "age"
    assert err.expected == "Int"
    assert err.got == "Str"


def test_optional_fields_default_none():
    err = RuleParseError("unexpected token")
    assert err.field is None and err.expected is None and err.got is None


def test_each_error_with_one_code_sets_it():
    assert SchemaParseError("x").code == "schema_parse"
    assert SchemaValidationError("x").code == "schema_validation"
    assert TypeMismatchError("x").code == "type_mismatch"
    assert DecisionValidationError("x").code == "record_validation"
    assert OperatorConflictError("x").code == "operator_conflict"
    assert UnsupportedExpressionError("x").code == "unsupported"
    assert ConfigError("x").code == "config"
    assert RuleParseError("x").code is None
    assert RuleParseError("x", code="syntax").code == "syntax"


def test_config_errors_are_value_errors():
    assert issubclass(ConfigError, ValueError)
    assert issubclass(ConfigError, AminoError)
    for operators in ("bogus", ["=", "is missing"]):
        with pytest.raises(ValueError) as info:
            amino.load_schema("x: Int", operators=operators)
        assert isinstance(info.value, ConfigError) and info.value.code == "config"
