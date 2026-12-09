"""Decision validation in strict and loose mode (SPEC.md section 8), through the public API."""

import pytest

import amino
from amino.errors import DecisionValidationError


def _eval(schema: str, decision: dict, mode: str = "strict", rule: str = "true"):
    engine = amino.load_schema(schema, decisions_mode=mode)
    return engine.compile([{"id": "r", "rule": rule}]).eval_single(decision)


def test_valid_decision_passes():
    result = _eval("age: Int\nname: Str", {"age": 25, "name": "Alice"}, rule="age = 25")
    assert result.matched == ["r"] and result.warnings == []


def test_missing_required_strict_raises():
    with pytest.raises(DecisionValidationError) as info:
        _eval("age: Int", {"name": "Alice"})
    assert info.value.code == "record_validation"


def test_missing_required_loose_warns():
    result = _eval("age: Int", {"name": "Alice"}, mode="loose")
    assert any("age" in w for w in result.warnings)


def test_optional_field_missing_is_fine():
    assert _eval("email: Str?", {}).warnings == []


def test_wrong_type_loose_drops_the_field():
    result = _eval("age: Int", {"age": "old"}, mode="loose", rule="age is missing")
    assert result.matched == ["r"]
    assert any("age" in w for w in result.warnings)


def test_bool_is_not_an_int():
    with pytest.raises(DecisionValidationError):
        _eval("age: Int", {"age": True})


def test_constraint_violation_strict_raises():
    with pytest.raises(DecisionValidationError):
        _eval("age: Int {min: 18}", {"age": 12})


def test_constraint_violation_loose_warns():
    assert _eval("age: Int {min: 18}", {"age": 12}, mode="loose").warnings


def test_custom_type_validator_runs():
    with pytest.raises(DecisionValidationError):
        _eval("ip: ipv4", {"ip": "999.1.1.1"})


def test_struct_fields_are_validated():
    with pytest.raises(DecisionValidationError):
        _eval("struct A { n: Int }\na: A", {"a": {"n": "x"}})


def test_registered_type_validator_runs():
    engine = amino.load_schema("code: zipcode", decisions_mode="strict")
    engine.register_type("zipcode", base="Str", validator=lambda v: len(v) == 5)
    compiled = engine.compile([{"id": "r", "rule": "code = '12345'"}])
    assert compiled.eval_single({"code": "12345"}).matched == ["r"]
    with pytest.raises(DecisionValidationError):
        compiled.eval_single({"code": "1234"})


def test_extra_keys_are_ignored():
    assert _eval("age: Int", {"age": 1, "id": 9, "other": [1]}).warnings == []
