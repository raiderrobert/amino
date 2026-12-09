"""How compiled rules evaluate, through the public API (SPEC.md section 9)."""

import amino

SCHEMA = "score: Int\nname: Str\nactive: Bool\ntags: List[Str]"


def _outcome(rule: str, record: dict, schema: str = SCHEMA) -> amino.Outcome:
    compiled = amino.load_schema(schema).compile([{"id": "r1", "rule": rule}])
    return compiled.outcomes([record])[0]["r1"]


def _value(rule: str, record: dict, schema: str = SCHEMA):
    outcome = _outcome(rule, record, schema)
    return outcome.value if outcome.kind == "value" else outcome.kind


def test_simple_equality_evaluates():
    assert _value("score = 500", {"score": 500}) is True
    assert _value("score = 500", {"score": 400}) is False


def test_and_short_circuits():
    assert _value("active = true and score > 100", {"active": False, "score": 0}) is False


def test_or_evaluates():
    assert _value("score < 0 or score > 1000", {"score": 1500}) is True


def test_not_evaluates():
    assert _value("not active", {"active": False}) is True


def test_in_list():
    assert _value("name in ['alice', 'bob']", {"name": "alice"}) is True
    assert _value("name in ['alice', 'bob']", {"name": "carol"}) is False


def test_contains_operator():
    assert _value("name contains 'ali'", {"name": "alice"}) is True


def test_function_call():
    schema = "score: Int\ndouble: (x: Int) -> Int"
    engine = amino.load_schema(schema, funcs={"double": lambda x: x * 2})
    compiled = engine.compile([{"id": "r1", "rule": "double(score) = 84"}])
    assert compiled.eval_single({"score": 42}).matched == ["r1"]


def test_dot_notation():
    schema = "struct Addr { city: Str }\naddr: Addr"
    assert _value("addr.city = 'SF'", {"addr": {"city": "SF"}}, schema) is True


def test_struct_argument_is_a_dict():
    schema = "struct Addr { city: Str, zip: Str? }\naddr: Addr\ncity_of: (a: Addr) -> Str"
    engine = amino.load_schema(schema, funcs={"city_of": lambda a: f"{a['city']}/{a['zip']}"})
    compiled = engine.compile([{"id": "r1", "rule": "city_of(addr) = 'SF/None'"}])
    assert compiled.eval_single({"addr": {"city": "SF"}}).matched == ["r1"]


def test_constant_expression():
    assert _value("true = true", {}) is True


def test_missing_field_is_unknown():
    assert _value("score > 100", {}) == "unknown"


def test_or_missing_field_evaluates_right_branch():
    assert _value("score > 100 or active = true", {"active": True}) is True


def test_and_missing_field_is_unknown_unless_the_other_side_is_false():
    assert _value("score > 100 and active = true", {"active": True}) == "unknown"
    assert _value("score > 100 and active = true", {"active": False}) is False


def test_not_of_unknown_is_unknown():
    assert _value("not (score > 100)", {}) == "unknown"


def test_presence_tests():
    schema = "score: Int?"
    assert _value("score is missing", {}, schema) is True
    assert _value("score is not missing", {"score": 1}, schema) is True


def test_function_result_of_the_wrong_type_is_an_error():
    engine = amino.load_schema("score: Int\nf: (x: Int) -> Int", funcs={"f": lambda x: "seven"})
    outcome = engine.compile([{"id": "r1", "rule": "f(score) > 1"}]).outcomes([{"score": 1}])[0]["r1"]
    assert outcome.kind == "error"
