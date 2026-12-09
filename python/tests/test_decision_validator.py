"""Decision validation in strict and loose mode (SPEC.md section 8), through the public API."""

import uuid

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


def test_undeclared_values_of_any_type_are_ignored():
    cyclic: list = []
    cyclic.append(cyclic)
    decision = {"age": 30, "id": uuid.UUID(int=0), "blob": object(), 7: "a key that is not a string", "loop": cyclic}
    for mode in ("strict", "loose"):
        result = _eval("age: Int", decision, mode=mode, rule="age = 30")
        assert result.matched == ["r"]
        assert result.id == uuid.UUID(int=0)
        assert result.warnings == []


def test_a_declared_value_with_no_json_form_does_not_conform():
    result = _eval("age: Int?", {"age": object()}, mode="loose", rule="age is missing")
    assert result.matched == ["r"]
    assert result.diagnostics == [amino.Diagnostic("record_validation", "age", result.warnings[0])]
    with pytest.raises(DecisionValidationError) as info:
        _eval("age: Int?", {"age": object()}, mode="strict")
    assert (info.value.code, info.value.field) == ("record_validation", "age")


def test_strict_errors_name_the_first_failing_field():
    with pytest.raises(DecisionValidationError) as info:
        _eval("struct A { n: Int }\na: A\nb: Str", {"a": {"n": "x"}})
    assert info.value.field == "a.n"
    assert info.value.code == "record_validation"
    assert "a.n" in info.value.message and "b" in info.value.message


def test_loose_warnings_have_structured_diagnostics():
    result = _eval("age: Int\nname: Str", {"age": "old"}, mode="loose")
    assert [d.field for d in result.diagnostics] == ["age", "name"]
    assert {d.code for d in result.diagnostics} == {"record_validation"}
    assert [d.message for d in result.diagnostics] == result.warnings
