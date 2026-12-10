"""Run the shared conformance corpus in spec/conformance/ against this implementation.

Every host must pass these. A case whose ``xfail`` map has a ``python`` entry
describes required behaviour this implementation does not have yet; it is a
strict expected failure, so fixing the gap forces the marker off.

Errors are checked by their code (SPEC.md section 11) and by the class that
code maps to. Eval cases check each rule's ``unknown`` and ``error`` outcome
lists as well as its matches (section 9.7).
"""

import json
import math
import pathlib

import pytest

import amino
from amino.errors import (
    AminoError,
    RuleParseError,
    SchemaParseError,
    SchemaValidationError,
    TypeMismatchError,
)

CORPUS = pathlib.Path(__file__).resolve().parents[2] / "spec" / "conformance"

ERROR_CLASSES: dict[str, type[AminoError]] = {
    "syntax": RuleParseError,
    "unknown_field": RuleParseError,
    "unknown_function": RuleParseError,
    "unknown_operator": RuleParseError,
    "type_mismatch": TypeMismatchError,
    "depth_exceeded": RuleParseError,
    "length_exceeded": RuleParseError,
    "schema_parse": SchemaParseError,
    "schema_validation": SchemaValidationError,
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


TEST_VALIDATORS = {"accept": lambda _value: True, "true_only": lambda value: value is True}

TEST_FUNCTIONS = {
    "fail": _fail,
    "is_null": lambda x=None: x is None,
    "is_negative_zero": _is_negative_zero,
    "negative_zero": lambda: -0.0,
}


def _load(kind: str) -> list[tuple[str, dict, dict]]:
    out = []
    for path in sorted((CORPUS / kind).glob("*.json")):
        doc = json.loads(path.read_text(encoding="utf-8"))
        for case in doc["cases"]:
            out.append((path.stem, doc, case))
    return out


def _param(file: str, doc: dict, case: dict, label: str, source: str | None = None):
    marks = []
    reason = case.get("xfail", {}).get("python")
    if reason is not None:
        marks.append(pytest.mark.xfail(reason=f"python: {reason}", strict=True))
    if source is None:
        return pytest.param(doc, case, id=f"{file}::{label}", marks=marks)
    return pytest.param(doc, case, source, id=f"{source}::{file}::{label}", marks=marks)


SOURCES = ("schema", "export")


def _placeholder(*_args):
    raise RuntimeError("parse cases never evaluate a custom operator")


_ENGINES: dict[tuple[int, str], amino.Engine] = {}


def _engine(doc: dict, source: str = "schema") -> amino.Engine:
    """The engine for a file: from its schema, or from the export of its schema (spec/conformance/README.md)."""
    key = (id(doc), source)
    if key not in _ENGINES:
        operators = doc.get("operators", "standard")
        preset = operators["preset"] if isinstance(operators, dict) else operators
        funcs = {name: TEST_FUNCTIONS[impl] for name, impl in doc.get("functions", {}).items()}
        text = (
            doc["schema"] if source == "schema" else _with_types(amino.load_schema(doc["schema"]), doc).export_schema()
        )
        engine = _with_types(amino.load_schema(text, operators=preset, funcs=funcs), doc)
        for d in operators.get("custom", []) if isinstance(operators, dict) else []:
            token = {"keyword": d["token"]} if d["token"][0].isalpha() or d["token"] == "_" else {"symbol": d["token"]}
            engine.register_operator(
                **token,
                kind=d["fixity"],
                fn=_placeholder,
                binding_power=d["binding_power"],
                associativity=d.get("associativity", "left"),
                input_types=tuple(d["input_types"]),
                return_type=d["result_type"],
            )
        _ENGINES[key] = engine
    return _ENGINES[key]


def _with_types(engine: amino.Engine, doc: dict) -> amino.Engine:
    """Register a file's custom types with the corpus test validators."""
    for t in doc.get("types", []):
        engine.register_type(t["name"], t["base"], TEST_VALIDATORS[t["validator"]])
    return engine


def _assert_error(error: AminoError, code: str) -> None:
    assert error.code == code, f"expected {code}, got {error.code}: {error.message}"
    assert isinstance(error, ERROR_CLASSES[code]), f"{code} should raise {ERROR_CLASSES[code]}, got {type(error)}"


@pytest.mark.parametrize(
    "doc, case, source",
    [_param(f, d, c, c["name"], source) for f, d, c in _load("parse") for source in SOURCES],
)
def test_parse(doc, case, source):
    engine = _engine(doc, source)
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
    with pytest.raises(AminoError) as info:
        engine.parse(text)
    _assert_error(info.value, case["error"])


def _records(doc: dict) -> list[dict]:
    """The file's records, with any ``record_text`` values built from UTF-16 code units."""
    records = [dict(r) for r in doc["records"]]
    for entry in doc.get("record_text", []):
        for r in records:
            if r["id"] == entry["id"]:
                r[entry["field"]] = _utf16(entry["utf16"])
    return records


@pytest.mark.parametrize(
    "doc, case, source",
    [_param(f, d, c, c["expression"], source) for f, d, c in _load("eval") for source in SOURCES],
)
def test_eval(doc, case, source):
    engine = _engine(doc, source)
    records = _records(doc)
    if "reject" in case:
        with pytest.raises(AminoError) as info:
            engine.compile([{"id": "q", "rule": case["expression"]}])
        _assert_error(info.value, case["reject"])
        return
    compiled = engine.compile([{"id": "q", "rule": case["expression"]}])
    matched = sorted(r.id for r in compiled.eval(records) if "q" in r.matched)
    assert matched == case["matches"]
    outcomes = [o["q"] for o in compiled.outcomes(records)]
    ids = [r["id"] for r in records]
    assert sorted(i for i, o in zip(ids, outcomes, strict=True) if o.kind == "unknown") == case.get("unknown", [])
    errors = [(i, o) for i, o in zip(ids, outcomes, strict=True) if o.kind == "error"]
    assert sorted(i for i, _ in errors) == case.get("error", [])
    assert all(o.code == "evaluation" for _, o in errors)


def _schema_cases() -> list:
    out = []
    for path in sorted((CORPUS / "schema").glob("*.json")):
        doc = json.loads(path.read_text(encoding="utf-8"))
        out.extend(_param(path.stem, doc, case, case["name"]) for case in doc["cases"])
    return out


@pytest.mark.parametrize("doc, case", _schema_cases())
def test_schema(doc, case):
    if case["expect"] == "accept":
        amino.load_schema(case["schema"]).freeze()
        return
    assert case["expect"] == "reject", case
    with pytest.raises(AminoError) as info:
        amino.load_schema(case["schema"]).freeze()
    _assert_error(info.value, case["error"])


def _accepted_schemas() -> list:
    out = []
    for path in sorted((CORPUS / "schema").glob("*.json")):
        doc = json.loads(path.read_text(encoding="utf-8"))
        out.extend(
            pytest.param(case["schema"], {}, id=f"schema/{path.stem}::{case['name']}")
            for case in doc["cases"]
            if case["expect"] == "accept"
        )
    for kind in ("parse", "eval"):
        for path in sorted((CORPUS / kind).glob("*.json")):
            doc = json.loads(path.read_text(encoding="utf-8"))
            out.append(pytest.param(doc["schema"], doc, id=f"{kind}/{path.stem}"))
    return out


@pytest.mark.parametrize("text, doc", _accepted_schemas())
def test_export_round_trips(text, doc):
    """SPEC.md section 5.10: the export loads, with the same custom types, and exports to the same text. The parse
    and eval tests also run every case against the engine loaded from the export."""
    exported = _with_types(amino.load_schema(text), doc).export_schema()
    assert _with_types(amino.load_schema(exported), doc).export_schema() == exported
