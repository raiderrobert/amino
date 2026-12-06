"""Compare JSON-lines result files case by case and report any difference.

Usage: python compare_results.py [--only FILE_PREFIX ...] a.jsonl b.jsonl [c.jsonl ...]
"""

from __future__ import annotations

import json
import sys


def load(path: str, only: list[str]) -> dict:
    out = {}
    with open(path) as f:
        for line in f:
            if line.strip():
                row = json.loads(line)
                if not only or any(row["file"].startswith(p) for p in only):
                    out[(row["file"], str(row["case"]))] = row["result"]
    return out


def main() -> int:
    args = sys.argv[1:]
    only = []
    while args and args[0] == "--only":
        only.append(args[1])
        args = args[2:]
    paths = args
    runs = [load(p, only) for p in paths]
    keys = set().union(*runs)
    differences = 0
    for key in sorted(keys):
        values = [r.get(key) for r in runs]
        if any(v != values[0] for v in values[1:]):
            differences += 1
            if differences <= 20:
                print(f"DIFF {key}:")
                for p, v in zip(paths, values, strict=True):
                    print(f"  {p}: {json.dumps(v, ensure_ascii=False)}")
    print(f"{len(keys)} cases compared across {len(paths)} runs: {differences} differences")
    return 1 if differences else 0


if __name__ == "__main__":
    sys.exit(main())
