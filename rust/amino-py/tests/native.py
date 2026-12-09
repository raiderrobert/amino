"""Check what the corpus runner cannot: exact numbers, records bound to their engine, outcomes for expressions of
any type, validation reports, and hostile records.

Usage: python tests/native.py
"""

from __future__ import annotations

import math

from amino._core import Engine, Outcome, RecordReport
from amino.errors import AminoError


def raises(code: str, fn, *args) -> None:
    try:
        fn(*args)
    except AminoError as e:
        assert e.code == code, (e.code, code)
        return
    raise AssertionError(f"expected AminoError {code}")


def main() -> None:
    ints = Engine("n: Int?\nf: Float?")
    assert ints.compile("n = 1152921504606846976").filter([{"n": 2**60}]) == [True]
    assert ints.compile("n = 5").filter([{"n": 5.0}, {"n": True}]) == [True, False]
    assert ints.compile("f = 9007199254740992").filter([{"f": 9007199254740993}]) == [True]
    assert ints.compile("n").outcomes([{"n": 5}, {}]) == [
        Outcome("value", 5, None, None),
        Outcome("unknown", None, None, None),
    ]
    raises("type_mismatch", ints.compile("n").filter, [{"n": 5}])
    for zero in (ints.compile("f").outcomes([{"f": -0.0}])[0].value, ints.compile("-0.0").outcomes([{}])[0].value):
        assert zero == 0.0 and math.copysign(1.0, zero) > 0

    x = Engine("x: Int")
    minimum = Engine("x: Int {min: 5}")
    loaded = x.load([{"x": 3}])
    assert x.compile("x = 3").filter(loaded) == [True]
    raises("config", minimum.compile("x = 3").filter, loaded)
    raises("config", minimum.compile("x = 3").outcomes, loaded)
    assert minimum.load([{"x": 3}]).reports() == [RecordReport(True, ["x"], None, None, [])]
    assert minimum.validate_record({"x": 3}) == RecordReport(True, ["x"], None, None, [])

    strict = Engine("x: Int {min: 5}", mode="strict")
    rejected = strict.load([{"x": 3}, {"x": 7}])
    assert rejected.reports()[0].code == "record_validation"
    assert rejected.reports()[0].paths == ["x"]
    assert [o.kind for o in strict.compile("x = 7").outcomes(rejected)] == ["rejected", "value"]
    assert strict.compile("x = 7").outcomes(rejected)[0].code == "record_validation"

    cyclic: dict = {"x": 1}
    cyclic["self"] = cyclic
    assert x.compile("x = 1").filter([cyclic]) == [True]
    deep: object = 1
    for _ in range(10_000):
        deep = [deep]
    assert x.compile("x = 1").filter([{"x": 1, "junk": deep, "id": object(), 3: "key"}]) == [True]
    assert x.load([{"x": object()}]).reports() == [RecordReport(True, ["x"], None, None, [])]
    report = strict.validate_record({"x": object()})
    assert (report.ok, report.code, report.paths) == (False, "record_validation", ["x"])
    print("native python: ok")


if __name__ == "__main__":
    main()
