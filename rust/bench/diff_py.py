"""Run the generated differential inputs through the Python wrapper and write JSON lines.

The lines match what diff_wasm.mjs and amino-core's differential test write: every expression's validation, every
eval expression's matches and outcomes, and the validation report for each loaded record.

Usage: python diff_py.py cases.json out.jsonl
"""

from __future__ import annotations

import json
import struct
import sys

from amino._core import Engine, Outcome, RecordReport
from amino.errors import AminoError


def canonical(o: Outcome) -> str:
    if o.kind != "value":
        return o.kind
    v = o.value
    if isinstance(v, bool):
        return f"b:{'true' if v else 'false'}"
    if isinstance(v, str):
        return f"s:{v}"
    if isinstance(v, float):
        return f"f:{struct.pack('>d', v).hex()}"
    return f"i:{v}"


def report(r: RecordReport) -> dict:
    return {"ok": True, "warnings": r.warnings} if r.ok else {"ok": False, "code": r.code, "message": r.message}


def error(e: AminoError) -> dict:
    return {"ok": False, "code": e.code, "message": e.message, "offset": e.offset}


def main() -> None:
    with open(sys.argv[1]) as f:
        doc = json.load(f)
    engine = Engine(doc["schema"])
    lines = []
    for i, text in enumerate(doc["expressions"]):
        v = engine.validate(text)
        if v.ok:
            result = {"ok": True, "type": v.type}
        else:
            result = {"ok": False, "code": v.code, "message": v.message, "offset": v.offset}
        lines.append(json.dumps({"file": "validate", "case": i, "result": result}))
    loaded = engine.load(doc["records"])
    lines.append(json.dumps({"file": "reports", "case": 0, "result": [report(r) for r in loaded.reports()]}))
    ids = [r["id"] for r in doc["records"]]
    for i, text in enumerate(doc["eval_expressions"]):
        try:
            rule = engine.compile(text)
        except AminoError as e:
            lines.append(json.dumps({"file": "filter", "case": i, "result": error(e)}))
            continue
        try:
            flags = rule.filter(doc["records"])
            loaded_flags = rule.filter(loaded)
            result = {
                "ok": True,
                "matches": [r for r, m in zip(ids, flags, strict=True) if m],
                "matchesLoaded": [r for r, m in zip(ids, loaded_flags, strict=True) if m],
            }
        except AminoError as e:
            result = error(e)
        lines.append(json.dumps({"file": "filter", "case": i, "result": result}))
        outcomes = {
            "outcomes": [canonical(o) for o in rule.outcomes(doc["records"])],
            "loadedOutcomes": [canonical(o) for o in rule.outcomes(loaded)],
        }
        lines.append(json.dumps({"file": "outcomes", "case": i, "result": outcomes}))
    with open(sys.argv[2], "w") as out:
        out.write("\n".join(lines) + "\n")


if __name__ == "__main__":
    main()
