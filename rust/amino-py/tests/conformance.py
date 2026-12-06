"""Run spec/conformance through the Python wrapper.

Prints the pass count per file and writes each case's result as JSON lines to the path in argv[1], in the
format amino-core's conformance test writes. The wrapper cannot register custom operators or functions yet, so
files that need them are skipped. A case with only a UTF-8 form of its text does not apply.

Usage: python tests/conformance.py [results.jsonl]
"""

from __future__ import annotations

import json
import sys
from pathlib import Path

from amino_rs import AminoError, Engine, Outcome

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


def needs_registration(doc: dict) -> bool:
    return isinstance(doc.get("operators"), dict) or "functions" in doc


def run() -> tuple[list[dict], list[str]]:
    outcomes = []
    skipped = []
    for kind in ("schema", "parse", "eval"):
        for path in sorted((CORPUS / kind).glob("*.json")):
            file = f"{kind}/{path.name}"
            doc = json.loads(path.read_text())
            if needs_registration(doc):
                skipped.append(file)
                continue
            engine = None if kind == "schema" else Engine(doc["schema"], operators=doc.get("operators", "standard"))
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
    return outcomes, skipped


def main() -> int:
    outcomes, skipped = run()
    files = list(dict.fromkeys(o["file"] for o in outcomes))
    passed = 0
    for f in files:
        cases = [o for o in outcomes if o["file"] == f]
        p = sum(o["pass"] for o in cases)
        passed += p
        print(f"{f:32} {p:>3}/{len(cases)}")
    print(f"{'total':32} {passed:>3}/{len(outcomes)}")
    for f in skipped:
        print(f"skipped {f}: needs custom operator or function registration")
    for o in outcomes:
        if not o["pass"]:
            print(f"FAIL {o['file']} :: {o['case']} -> {json.dumps(o['result'])}")
    if len(sys.argv) > 1:
        with open(sys.argv[1], "w") as out:
            for o in outcomes:
                out.write(json.dumps({"file": o["file"], "case": o["case"], "result": o["result"]}) + "\n")
    return 0 if passed == len(outcomes) else 1


if __name__ == "__main__":
    sys.exit(main())
