"""Run spec/conformance through the Python wrapper.

Prints the pass count per file and writes each case's outcome as JSON lines to the path in argv[1], in the
format amino-core's conformance test writes.

Usage: python tests/conformance.py [results.jsonl]
"""

from __future__ import annotations

import json
import sys
from pathlib import Path

from amino_rs import AminoError, Engine

CORPUS = Path(__file__).resolve().parents[3] / "spec" / "conformance"


def expand(expression: str) -> str:
    if expression.startswith("@deep:"):
        n = int(expression.split(":", 1)[1])
        return "(" * n + "score > 1" + ")" * n
    if expression.startswith("@long:"):
        n = int(expression.split(":", 1)[1])
        return "score > 1" + " " * (n - len("score > 1"))
    return expression


def error_result(e: AminoError) -> dict:
    return {"ok": False, "code": e.code, "message": e.message, "offset": e.offset}


def run() -> list[dict]:
    outcomes = []
    for kind in ("schema", "parse", "eval"):
        for path in sorted((CORPUS / kind).glob("*.json")):
            file = f"{kind}/{path.name}"
            doc = json.loads(path.read_text())
            engine = None if kind == "schema" else Engine(doc["schema"], operators=doc.get("operators", "standard"))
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
                    v = engine.validate(expand(case["expression"]))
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
                    try:
                        rule = engine.compile(case["expression"])
                        flags = rule.filter(doc["records"])
                        matches = sorted(r["id"] for r, f in zip(doc["records"], flags, strict=True) if f)
                        result = {"ok": True, "matches": matches}
                    except AminoError as e:
                        result = error_result(e)
                    ok = result["ok"] and result["matches"] == case["matches"]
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
    return 0 if passed == len(outcomes) else 1


if __name__ == "__main__":
    sys.exit(main())
