"""Functions, custom operators, and custom type validators: what Python code receives and how it is kept."""

import gc
import weakref

import pytest

import amino
from amino import _core

UNION_SCHEMA = """
struct A { a: Str }
struct B { b: Str }
items: List[A|B]
f: (v: List[A|B]) -> Bool
g: (v: List[B|A]) -> Bool
"""


def test_callbacks_get_the_struct_the_record_holds():
    seen = []

    def record(v):
        seen.append(v)
        return True

    engine = amino.load_schema(UNION_SCHEMA, funcs={"f": record, "g": record})
    engine.register_operator(
        symbol="~", kind="prefix", fn=record, binding_power=50, input_types=("List[A|B]",), return_type="Bool"
    )
    rules = [{"id": text, "rule": text} for text in ("f(items)", "g(items)", "~items")]
    result = engine.compile(rules).eval_single({"items": [{"b": "B"}, {"a": "A"}]})
    assert result.matched == ["f(items)", "g(items)", "~items"]
    assert seen == [[{"b": "B"}, {"a": "A"}]] * 3


def test_struct_arguments_carry_every_field():
    seen = []
    schema = "struct P { x: Int, y: Int? }\np: P\nshow: (p: P) -> Bool"
    engine = amino.load_schema(schema, funcs={"show": lambda p: seen.append(p) or True})
    assert engine.compile([{"id": "r", "rule": "show(p)"}]).eval_single({"p": {"x": 1}}).matched == ["r"]
    assert seen == [{"x": 1, "y": None}]


def _engine_with_a_callback_that_refers_to_it():
    engine = amino.load_schema("x: Int\nf: () -> Bool")
    engine.add_function("f", lambda: engine is not None)
    compiled = engine.compile([{"id": "r", "rule": "f()"}])
    return weakref.ref(engine), compiled


def test_a_callback_that_refers_to_its_engine_does_not_keep_it_alive():
    ref, compiled = _engine_with_a_callback_that_refers_to_it()
    gc.collect()
    assert compiled.eval_single({"x": 1}).matched == ["r"]
    del compiled
    gc.collect()
    assert ref() is None


class _Service:
    def __init__(self) -> None:
        self.engine = amino.load_schema("x: Int\npositive: (x: Int) -> Bool", funcs={"positive": self.positive})
        self.engine.register_type("even_int", base="Int", validator=self.even)
        self.rules = self.engine.compile([{"id": "p", "rule": "positive(x)"}])

    def positive(self, x: int) -> bool:
        return x > 0

    def even(self, x: int) -> bool:
        return x % 2 == 0


def test_a_service_that_owns_its_engine_can_be_collected():
    service = _Service()
    assert service.rules.eval_single({"x": 2}).matched == ["p"]
    ref = weakref.ref(service)
    del service
    gc.collect()
    assert ref() is None


def test_a_custom_operator_that_refers_to_its_engine_does_not_keep_it_alive():
    def make():
        engine = amino.load_schema("x: Int")
        engine.register_operator(
            keyword="near", fn=lambda a, b: engine is not None, binding_power=40, input_types=("Int", "Int")
        )
        engine.compile([{"id": "r", "rule": "x near 1"}]).eval_single({"x": 1})
        return weakref.ref(engine)

    ref = make()
    gc.collect()
    assert ref() is None


@pytest.mark.parametrize("raised", [KeyboardInterrupt, SystemExit, GeneratorExit])
def test_process_control_exceptions_propagate(raised):
    calls = []

    def stop(x):
        calls.append(x)
        raise raised

    engine = amino.load_schema("x: Int\nstop: (x: Int) -> Bool", funcs={"stop": stop})
    compiled = engine.compile([{"id": "r", "rule": "stop(x)"}])
    with pytest.raises(raised):
        compiled.eval([{"x": 1}, {"x": 2}, {"x": 3}])
    assert calls == [1]
    with pytest.raises(raised):
        compiled.outcomes([{"x": 4}])


def test_an_ordinary_exception_is_an_evaluation_error():
    def fail(x):
        raise ValueError("no")

    engine = amino.load_schema("x: Int\nfail: (x: Int) -> Bool", funcs={"fail": fail})
    compiled = engine.compile([{"id": "r", "rule": "fail(x)"}])
    assert compiled.eval_single({"x": 1}).matched == []
    outcome = compiled.outcomes([{"x": 1}])[0]["r"]
    assert (outcome.kind, outcome.code) == ("error", "evaluation")
    assert "ValueError: no" in (outcome.message or "")


def test_an_interrupt_in_a_validator_propagates_and_leaves_the_engine_usable():
    state = {"stop": True}

    def check(v):
        if state["stop"]:
            raise KeyboardInterrupt
        return True

    engine = amino.load_schema("code: zipcode")
    engine.register_type("zipcode", base="Str", validator=check)
    compiled = engine.compile([{"id": "r", "rule": "code = '1'"}])
    with pytest.raises(KeyboardInterrupt):
        compiled.eval_single({"code": "1"})
    state["stop"] = False
    assert compiled.eval_single({"code": "1"}).matched == ["r"]


def test_a_validator_that_raises_rejects_the_value():
    def check(v):
        raise RuntimeError("broken validator")

    engine = amino.load_schema("code: zipcode")
    engine.register_type("zipcode", base="Str", validator=check)
    result = engine.compile([{"id": "r", "rule": "code is missing"}]).eval_single({"code": "1"})
    assert result.matched == ["r"]
    assert result.warnings


def test_a_compiled_rule_keeps_its_callables_after_the_engine_object_goes():
    engine = _core.Engine("x: Int\nf: (x: Int) -> Bool", functions={"f": lambda x: x > 0})
    rule = engine.compile("f(x)")
    del engine
    gc.collect()
    assert rule.filter([{"x": 1}, {"x": -1}]) == [True, False]


def test_a_cycle_through_a_compiled_rule_is_collected():
    class Holder:
        rule = None

    holder = Holder()
    engine = _core.Engine("x: Int\nf: (x: Int) -> Bool", functions={"f": lambda x, h=holder: h.rule is not None})
    holder.rule = engine.compile("f(x)")
    assert holder.rule.filter([{"x": 1}]) == [True]
    ref = weakref.ref(holder)
    del engine, holder
    gc.collect()
    assert ref() is None


def test_an_interrupt_from_a_validator_result_propagates():
    class Answer:
        def __bool__(self) -> bool:
            raise KeyboardInterrupt

    engine = amino.load_schema("code: zipcode")
    engine.register_type("zipcode", base="Str", validator=lambda v: Answer())
    with pytest.raises(KeyboardInterrupt):
        engine.compile([{"id": "r", "rule": "code is missing"}]).eval_single({"code": "1"})
