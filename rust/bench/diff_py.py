"""Run the generated differential inputs through the Python wrapper and write JSON lines.

Usage: python diff_py.py cases.json out.jsonl
"""

from __future__ import annotations

import json
import sys

from amino_rs import AminoError, Engine


def main() -> None:
    with open(sys.argv[1]) as f:
        doc = json.load(f)
    engine = Engine(doc["schema"])
    loaded = engine.load(doc["records"])
    lines = []
    for i, text in enumerate(doc["expressions"]):
        v = engine.validate(text)
        if v.ok:
            result = {"ok": True, "type": v.type}
        else:
            result = {"ok": False, "code": v.code, "message": v.message, "offset": v.offset}
        lines.append(json.dumps({"file": "validate", "case": i, "result": result}))
    for i, text in enumerate(doc["eval_expressions"]):
        try:
            rule = engine.compile(text)
            flags = rule.filter(doc["records"])
            loaded_flags = rule.filter(loaded)
            result = {
                "ok": True,
                "matches": [r["id"] for r, m in zip(doc["records"], flags, strict=True) if m],
                "matchesLoaded": [r["id"] for r, m in zip(doc["records"], loaded_flags, strict=True) if m],
            }
        except AminoError as e:
            result = {"ok": False, "code": e.code, "message": e.message, "offset": e.offset}
        lines.append(json.dumps({"file": "filter", "case": i, "result": result}))
    with open(sys.argv[2], "w") as out:
        out.write("\n".join(lines) + "\n")


if __name__ == "__main__":
    main()
