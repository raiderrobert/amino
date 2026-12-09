"""Operator presets and custom operator registration (SPEC.md sections 6.4 and 6.5)."""

import pytest

import amino
from amino.errors import AminoError, OperatorConflictError, RuleParseError

SCHEMA = "score: Int\nname: Str\nip: ipv4\nnet: cidr"


def _matches(engine: amino.Engine, rule: str, record: dict) -> bool:
    return engine.compile([{"id": "r", "rule": rule}]).eval_single(record).matched == ["r"]


def test_prefix_operator():
    engine = amino.load_schema(SCHEMA)
    engine.register_operator(
        symbol="~", kind="prefix", fn=lambda x: -x, binding_power=50, input_types=("Int",), return_type="Int"
    )
    assert _matches(engine, "~score = -3", {"score": 3})


def test_type_dispatch():
    engine = amino.load_schema(SCHEMA)
    engine.register_operator(
        symbol="|", fn=lambda a, b: a + b, binding_power=60, input_types=("Int", "Int"), return_type="Int"
    )
    engine.register_operator(
        symbol="|", fn=lambda a, b: f"{a}{b}", binding_power=60, input_types=("Str", "Str"), return_type="Str"
    )
    assert _matches(engine, "score | 1 = 3", {"score": 2})
    assert _matches(engine, "name | 'b' = 'ab'", {"name": "a"})
    assert engine.parse("name | 'b'").ast.root.fn is not None


def test_custom_overload_of_a_builtin_token():
    engine = amino.load_schema(SCHEMA)
    engine.register_operator(
        keyword="in",
        fn=lambda ip, net: net.startswith(ip.split(".")[0]),
        binding_power=40,
        associativity="none",
        input_types=("ipv4", "cidr"),
        return_type="Bool",
    )
    assert _matches(engine, "ip in net", {"ip": "10.0.0.1", "net": "10.0.0.0/8"})
    assert _matches(engine, "name in ['a']", {"name": "a"})


def test_right_associative_operator():
    engine = amino.load_schema(SCHEMA)
    engine.register_operator(
        symbol="^",
        fn=lambda a, b: a**b,
        binding_power=70,
        associativity="right",
        input_types=("Int", "Int"),
        return_type="Int",
    )
    assert _matches(engine, "2 ^ 3 ^ 2 = score", {"score": 512})


def test_conflict_same_types_raises():
    engine = amino.load_schema(SCHEMA)
    engine.register_operator(
        symbol="~~", fn=lambda a, b: True, binding_power=45, input_types=("Int", "Int"), return_type="Bool"
    )
    with pytest.raises(OperatorConflictError):
        engine.register_operator(
            symbol="~~", fn=lambda a, b: False, binding_power=45, input_types=("Int", "Int"), return_type="Bool"
        )


def test_builtin_token_with_another_binding_power_raises():
    engine = amino.load_schema(SCHEMA)
    with pytest.raises(OperatorConflictError):
        engine.register_operator(
            symbol="=", fn=lambda a, b: True, binding_power=45, input_types=("ipv4", "ipv4"), return_type="Bool"
        )


def test_wildcard_types_are_refused():
    engine = amino.load_schema(SCHEMA)
    with pytest.raises(ValueError, match="wildcard"):
        engine.register_operator(keyword="near", fn=lambda a, b: True, binding_power=40, associativity="none")


def test_unknown_operand_type_is_reported_when_the_engine_freezes():
    engine = amino.load_schema(SCHEMA)
    engine.register_operator(
        keyword="near", fn=lambda a, b: True, binding_power=40, associativity="none", input_types=("Point", "Point")
    )
    with pytest.raises(AminoError) as info:
        engine.parse("score = 1")
    assert info.value.code == "config"


def test_standard_preset():
    engine = amino.load_schema(SCHEMA)
    assert _matches(engine, "score = 1 and name contains 'a'", {"score": 1, "name": "abc"})


def test_minimal_preset():
    engine = amino.load_schema(SCHEMA, operators="minimal")
    with pytest.raises(RuleParseError) as info:
        engine.parse("score = 1")
    assert info.value.code == "unknown_operator"
    engine.parse("not (score is missing)")


def test_explicit_list_preset():
    engine = amino.load_schema(SCHEMA, operators=["=", "!="])
    engine.parse("score = 1 and score != 2")
    with pytest.raises(RuleParseError):
        engine.parse("score > 1")


def test_binding_powers():
    engine = amino.load_schema("a: Bool\nb: Bool\nc: Bool")
    root = engine.parse("a or b and not c").ast.root
    assert root.op_token == "or"
    assert root.right.op_token == "and"
    assert root.right.right.op_token == "not"
