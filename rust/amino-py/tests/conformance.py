"""Run spec/conformance through the Python binding, by way of the amino package's thin layer over it.

Prints the pass count per file and writes each case's result as JSON lines to the path in argv[1], in the
format amino-core's conformance test writes. Custom operators are registered without an implementation, and
functions and custom types with the corpus test functions and validators, as amino-core's test does. A case with
only a UTF-8 form of its text does not apply.

Usage: python tests/conformance.py [results.jsonl]
"""

from __future__ import annotations

import json
import math
import sys
from pathlib import Path

from amino._core import Engine, OperatorSpec, Outcome
from amino.errors import AminoError

CORPUS = Path(__file__).resolve().parents[3] / "spec" / "conformance"


def expand(expression: str) -> str:
    macro, _, rest = expression.partition(":")
    count, _, text = rest.partition(":")
    has_text = rest.count(":") >= 1
    if macro == "@deep":
        n = int(count)
        return "(" * n + (text if has_text else "score > 1") + ")" * n
    if macro == "@open":
        return "(" * int(count) + text
    if macro == "@long":
        n = int(count)
        if has_text:
            return "score > 1" + " " * (n - 9 - len(text)) + text
        return "score > 1" + " " * (n - 9)
    return expression


def from_utf16(units: list[int]) -> str:
    return "".join(chr(u) for u in units)


def error_result(e: AminoError) -> dict:
    return {"ok": False, "code": e.code, "message": e.message, "offset": e.offset}


OUTCOME_KEYS = {"matches": "true", "unknown": "unknown", "error": "error"}


def ids_with(ids: list[int], outcomes: list[str], outcome: str) -> list[int]:
    return sorted(i for i, o in zip(ids, outcomes, strict=True) if o == outcome)


def outcome_class(o: Outcome) -> str:
    if o.kind == "value":
        return "true" if o.value is True else "false"
    return o.kind


def fail(*_args: object) -> object:
    raise RuntimeError("corpus test function fail")


TEST_VALIDATORS = {"accept": lambda _value: True, "true_only": lambda value: value is True}

TEST_FUNCTIONS = {
    "fail": fail,
    "is_null": lambda x=None: x is None,
    "is_negative_zero": lambda x=None: isinstance(x, float) and x == 0.0 and math.copysign(1.0, x) < 0,
    "negative_zero": lambda: -0.0,
}


def engine_for(doc: dict) -> Engine:
    operators = doc.get("operators", "standard")
    custom = []
    if isinstance(operators, dict):
        for d in operators.get("custom", []):
            fixity = "prefix" if d["fixity"] == "prefix" else d["associativity"]
            spec = OperatorSpec(d["token"], fixity, d["binding_power"], tuple(d["input_types"]), d["result_type"])
            custom.append((spec, None))
        operators = operators["preset"]
    functions = {name: TEST_FUNCTIONS[impl] for name, impl in doc.get("functions", {}).items()}
    types = [(t["name"], t["base"], TEST_VALIDATORS[t["validator"]]) for t in doc.get("types", [])]
    return Engine(doc["schema"], operators=operators, types=types, custom_operators=custom, functions=functions)


def round_trip(schema: str, doc: dict) -> str | None:
    """SPEC.md section 5.10: the export of an accepted schema loads, with the file's custom types, and exports to
    the same text. Returns what went wrong, or None."""
    types = [(t["name"], t["base"], TEST_VALIDATORS[t["validator"]]) for t in doc.get("types", [])]
    try:
        exported = Engine(schema, types=types).export()
    except AminoError:
        return None
    try:
        again = Engine(exported, types=types).export()
    except AminoError as e:
        return f"the export does not load: {e}"
    return None if again == exported else f"the export does not round-trip: {exported!r} became {again!r}"


def round_trips() -> list[str]:
    problems = []
    for kind in ("schema", "parse", "eval"):
        for path in sorted((CORPUS / kind).glob("*.json")):
            doc = json.loads(path.read_text())
            schemas = [c["schema"] for c in doc["cases"]] if kind == "schema" else [doc["schema"]]
            for schema in schemas:
                problem = round_trip(schema, {} if kind == "schema" else doc)
                if problem is not None:
                    problems.append(f"{kind}/{path.name}: {problem}")
    return problems


def run() -> list[dict]:
    outcomes = []
    for kind in ("schema", "parse", "eval"):
        for path in sorted((CORPUS / kind).glob("*.json")):
            file = f"{kind}/{path.name}"
            doc = json.loads(path.read_text())
            engine = None if kind == "schema" else engine_for(doc)
            if kind == "eval":
                for t in doc.get("record_text", []):
                    record = next(r for r in doc["records"] if r["id"] == t["id"])
                    record[t["field"]] = from_utf16(t["utf16"])
            for case in doc["cases"]:
                if kind == "schema":
                    try:
                        Engine(case["schema"])
                        result = {"ok": True}
                    except AminoError as e:
                        result = error_result(e)
                    if case["expect"] == "accept":
                        ok = result["ok"]
                    else:
                        ok = not result["ok"] and result["code"] == case["error"]
                    outcomes.append({"file": file, "case": case["name"], "result": result, "pass": ok})
                elif kind == "parse":
                    if "expression" in case:
                        text = expand(case["expression"])
                    elif "utf16" in case["expression_text"]:
                        text = from_utf16(case["expression_text"]["utf16"])
                    else:
                        continue
                    v = engine.validate(text)
                    if v.ok:
                        result = {"ok": True, "type": v.type}
                    else:
                        result = {"ok": False, "code": v.code, "message": v.message, "offset": v.offset}
                    if case["expect"] == "accept":
                        ok = result["ok"] and result["type"] == case["type"]
                    else:
                        ok = not result["ok"] and result["code"] == case["error"]
                    outcomes.append({"file": file, "case": case["name"], "result": result, "pass": ok})
                else:
                    ids = [r["id"] for r in doc["records"]]
                    try:
                        rule = engine.compile(case["expression"])
                        rule.filter(doc["records"])
                        got = [outcome_class(o) for o in rule.outcomes(doc["records"])]
                        result = {"ok": True, **{k: ids_with(ids, got, o) for k, o in OUTCOME_KEYS.items()}}
                    except AminoError as e:
                        result = error_result(e)
                    if "reject" in case:
                        ok = not result["ok"] and result["code"] == case["reject"]
                    else:
                        ok = result["ok"] and all(
                            sorted(case.get(k, [])) == result[k] for k in ("matches", "unknown", "error")
                        )
                    outcomes.append({"file": file, "case": case["expression"], "result": result, "pass": ok})
    return outcomes


def main() -> int:
    outcomes = run()
    files = list(dict.fromkeys(o["file"] for o in outcomes))
    passed = 0
    for f in files:
        cases = [o for o in outcomes if o["file"] == f]
        p = sum(o["pass"] for o in cases)
        passed += p
        print(f"{f:32} {p:>3}/{len(cases)}")
    print(f"{'total':32} {passed:>3}/{len(outcomes)}")
    for o in outcomes:
        if not o["pass"]:
            print(f"FAIL {o['file']} :: {o['case']} -> {json.dumps(o['result'])}")
    if len(sys.argv) > 1:
        with open(sys.argv[1], "w") as out:
            for o in outcomes:
                out.write(json.dumps({"file": o["file"], "case": o["case"], "result": o["result"]}) + "\n")
    problems = round_trips()
    for p in problems:
        print(f"FAIL export: {p}")
    print(f"{'export round trips':32} {'ok' if not problems else f'{len(problems)} failed'}")
    return 0 if passed == len(outcomes) and not problems else 1


if __name__ == "__main__":
    sys.exit(main())
