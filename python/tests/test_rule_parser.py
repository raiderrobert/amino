# tests/test_rule_parser.py
import pytest

import amino
from amino.errors import RuleParseError, TypeMismatchError
from amino.rules.ast import BinaryOp, FunctionCall, Literal, PresenceTest, UnaryOp, Variable


def _parse(rule: str, schema: str = "score: Int\nname: Str\nactive: Bool\ntags: List[Str]"):
    return amino.load_schema(schema).parse(rule).ast


def test_integer_literal():
    ast = _parse("500")
    assert isinstance(ast.root, Literal) and ast.root.value == 500 and ast.return_type == "Int"


def test_float_literal():
    ast = _parse("600.0")
    assert isinstance(ast.root, Literal) and ast.root.value == 600.0 and ast.root.type_name == "Float"


def test_string_literal():
    ast = _parse("'hello'")
    assert isinstance(ast.root, Literal) and ast.root.value == "hello"


def test_boolean_literal():
    ast = _parse("true")
    assert isinstance(ast.root, Literal) and ast.root.value is True


def test_variable_reference():
    ast = _parse("score")
    assert isinstance(ast.root, Variable) and ast.root.name == "score" and ast.root.type_name == "Int"


def test_simple_comparison():
    ast = _parse("score = 500")
    assert isinstance(ast.root, BinaryOp)
    assert ast.root.op_token == "=" and ast.root.fn is None


def test_comparison_precedence_over_and():
    ast = _parse("score > 400 and score < 800")
    assert isinstance(ast.root, BinaryOp)
    assert ast.root.op_token == "and"


def test_not_prefix():
    ast = _parse("not active")
    assert isinstance(ast.root, UnaryOp) and ast.root.op_token == "not"


def test_parentheses_grouping():
    ast = _parse("(score > 400 or score < 100) and active = true")
    assert ast.root.op_token == "and"
    assert ast.root.left.op_token == "or"


def test_in_list_membership():
    ast = _parse("name in ['foo', 'bar']")
    assert ast.root.op_token == "in"
    assert isinstance(ast.root.right, Literal) and ast.root.right.value == ["foo", "bar"]
    assert ast.root.right.type_name == "List[Str|Str]"


def test_not_in():
    ast = _parse("name not in ['a', 'b']")
    assert ast.root.op_token == "not in"


def test_contains_operator():
    ast = _parse("name contains 'ell'")
    assert ast.root.op_token == "contains"


def test_function_call():
    ast = _parse("check(score)", schema="score: Int\ncheck: (x: Int) -> Bool")
    assert isinstance(ast.root, FunctionCall) and ast.root.name == "check"
    assert [a.name for a in ast.root.args] == ["score"]


def test_dot_notation():
    ast = _parse("addr.city = 'SF'", schema="struct Addr { city: Str }\naddr: Addr")
    assert isinstance(ast.root, BinaryOp)
    assert isinstance(ast.root.left, Variable)
    assert ast.root.left.name == "addr.city"


def test_presence_test():
    ast = _parse("score is not missing", schema="score: Int?")
    assert isinstance(ast.root, PresenceTest) and ast.root.negated is True and ast.root.type_name == "Bool"


def test_unknown_variable_raises():
    with pytest.raises(RuleParseError, match="unknown field") as info:
        _parse("unknown_field = 1")
    assert info.value.code == "unknown_field"


def test_syntax_error_has_an_offset():
    with pytest.raises(RuleParseError) as info:
        _parse("score >")
    assert info.value.code == "syntax" and info.value.offset == 7


def test_type_mismatch_is_a_rule_parse_error():
    with pytest.raises(TypeMismatchError) as info:
        _parse("name > 1")
    assert isinstance(info.value, RuleParseError)


def test_membership_in_a_list_field_is_a_type_mismatch():
    with pytest.raises(TypeMismatchError):
        _parse("'a' in tags")


def test_or_lower_precedence_than_and():
    ast = _parse("active = true or score > 0 and score < 100")
    assert ast.root.op_token == "or"
    assert ast.root.right.op_token == "and"
