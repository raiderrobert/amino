"""Run the shared conformance corpus in spec/conformance/ against this implementation.

Every host must pass these. A case whose ``xfail`` map has a ``python`` entry
describes required behaviour this implementation does not have yet; it is a
strict expected failure, so fixing the gap forces the marker off.

The runner checks the ids an expression matches. It does not check the
``unknown`` and ``error`` outcome lists, because this host does not report
outcomes yet (SPEC.md section 9.7).
"""

import json
import math
import pathlib

import pytest

import amino
from amino.errors import AminoError, RuleParseError, SchemaParseError, SchemaValidationError, TypeMismatchError

CORPUS = pathlib.Path(__file__).resolve().parents[2] / "spec" / "conformance"

# Which Python error classes satisfy each named validation rule.
ERROR_CLASSES: dict[str, tuple[type[Exception], ...]] = {
    "syntax": (RuleParseError,),
    "unknown_field": (RuleParseError,),
    "unknown_function": (RuleParseError,),
    "unknown_operator": (RuleParseError,),
    "type_mismatch": (TypeMismatchError, RuleParseError),
    "depth_exceeded": (RuleParseError,),
    "length_exceeded": (RuleParseError,),
    "schema_parse": (SchemaParseError,),
    "schema_validation": (SchemaValidationError,),
}


def _expand(expression: str) -> str:
    """Corpus macros for inputs too large to write literally."""
    if not expression.startswith("@"):
        return expression
    name, _, rest = expression[1:].partition(":")
    count, _, text = rest.partition(":")
    n = int(count)
    if name == "deep":
        return "(" * n + (text or "score > 1") + ")" * n
    if name == "open":
        return "(" * n + text
    if name == "long":
        head = "score > 1"
        return head + " " * (n - len(head.encode()) - len(text.encode())) + text
    raise ValueError(f"unknown macro {expression!r}")


def _utf16(units: list[int]) -> str:
    """Build a string from UTF-16 code units, keeping unpaired surrogates."""
    return b"".join(u.to_bytes(2, "little") for u in units).decode("utf-16-le", "surrogatepass")


def _fail(*_args):
    raise RuntimeError("corpus test function fail")


def _is_negative_zero(x=None):
    return isinstance(x, float) and x == 0.0 and math.copysign(1.0, x) < 0


TEST_FUNCTIONS = {
    "fail": _fail,
    "is_null": lambda x=None: x is None,
    "is_negative_zero": _is_negative_zero,
    "negative_zero": lambda: -0.0,
}


def _load(kind: str) -> list[tuple[str, dict, dict]]:
    out = []
    for path in sorted((CORPUS / kind).glob("*.json")):
        doc = json.loads(path.read_text())
        for case in doc["cases"]:
            out.append((path.stem, doc, case))
    return out


def _param(file: str, doc: dict, case: dict, label: str):
    marks = []
    reason = case.get("xfail", {}).get("python")
    if reason is not None:
        marks.append(pytest.mark.xfail(reason=f"python: {reason}", strict=True))
    return pytest.param(doc, case, id=f"{file}::{label}", marks=marks)


_ENGINES: dict[int, amino.Engine] = {}


def _engine(doc: dict) -> amino.Engine:
    key = id(doc)
    if key not in _ENGINES:
        operators = doc.get("operators", "standard")
        preset = operators["preset"] if isinstance(operators, dict) else operators
        funcs = {name: TEST_FUNCTIONS[impl] for name, impl in doc.get("functions", {}).items()}
        engine = amino.load_schema(doc["schema"], operators=preset, funcs=funcs)
        for d in operators.get("custom", []) if isinstance(operators, dict) else []:
            token = {"keyword": d["token"]} if d["token"][0].isalpha() else {"symbol": d["token"]}
            engine.register_operator(
                **token,
                kind=d["fixity"],
                fn=lambda *args: None,
                binding_power=d["binding_power"],
                associativity="right" if d.get("associativity") == "right" else "left",
                input_types=tuple(d["input_types"]),
                return_type=d["result_type"],
            )
        _ENGINES[key] = engine
    return _ENGINES[key]


@pytest.mark.parametrize(
    "doc, case",
    [_param(f, d, c, c["name"]) for f, d, c in _load("parse")],
)
def test_parse(doc, case):
    engine = _engine(doc)
    if "expression_text" in case:
        if "utf16" not in case["expression_text"]:
            pytest.skip("applies to hosts whose strings are bytes")
        text = _utf16(case["expression_text"]["utf16"])
    else:
        text = _expand(case["expression"])
    if case["expect"] == "accept":
        expr = engine.parse(text)
        assert expr.ast.return_type == case["type"]
        return
    assert case["expect"] == "reject", case
    allowed = ERROR_CLASSES[case["error"]]
    with pytest.raises(AminoError) as info:
        engine.parse(text)
    assert isinstance(info.value, allowed), f"{case['error']} should raise one of {allowed}, got {type(info.value)}"


def _records(doc: dict) -> list[dict]:
    """The file's records, with any ``record_text`` values built from UTF-16 code units."""
    records = [dict(r) for r in doc["records"]]
    for entry in doc.get("record_text", []):
        for r in records:
            if r["id"] == entry["id"]:
                r[entry["field"]] = _utf16(entry["utf16"])
    return records


@pytest.mark.parametrize(
    "doc, case",
    [_param(f, d, c, c["expression"]) for f, d, c in _load("eval")],
)
def test_eval(doc, case):
    engine = _engine(doc)
    records = _records(doc)
    if "reject" in case:
        with pytest.raises(AminoError) as info:
            engine.compile([{"id": "q", "rule": case["expression"]}]).eval(records)
        assert isinstance(info.value, ERROR_CLASSES[case["reject"]])
        return
    compiled = engine.compile([{"id": "q", "rule": case["expression"]}])
    matched = sorted(r.id for r in compiled.eval(records) if "q" in r.matched)
    assert matched == case["matches"]


def _schema_cases() -> list:
    out = []
    for path in sorted((CORPUS / "schema").glob("*.json")):
        doc = json.loads(path.read_text())
        out.extend(_param(path.stem, doc, case, case["name"]) for case in doc["cases"])
    return out


@pytest.mark.parametrize("doc, case", _schema_cases())
def test_schema(doc, case):
    if case["expect"] == "accept":
        amino.load_schema(case["schema"])
        return
    assert case["expect"] == "reject", case
    allowed = ERROR_CLASSES[case["error"]]
    with pytest.raises(AminoError) as info:
        amino.load_schema(case["schema"])
    assert isinstance(info.value, allowed), f"{case['error']} should raise one of {allowed}, got {type(info.value)}"
