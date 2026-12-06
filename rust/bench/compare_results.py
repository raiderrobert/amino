"""Compare JSON-lines result files case by case and report any difference.

With `--subset`, only the cases present in every file are compared, and the count of the first file's cases that
the others leave out is reported; a wrapper skips files it cannot run yet. `--codes-only FILE_PREFIX` leaves
messages out of the comparison for those files, where runs build the same text from different forms.

Usage: python compare_results.py [--subset] [--only P ...] [--codes-only P ...] a.jsonl b.jsonl [c.jsonl ...]
"""

from __future__ import annotations

import json
import sys


def load(path: str, only: list[str], codes_only: list[str]) -> dict:
    out = {}
    with open(path) as f:
        for line in f:
            if line.strip():
                row = json.loads(line)
                if not only or any(row["file"].startswith(p) for p in only):
                    result = row["result"]
                    if any(row["file"].startswith(p) for p in codes_only):
                        result = {k: v for k, v in result.items() if k != "message"}
                    out[(row["file"], str(row["case"]))] = result
    return out


def main() -> int:
    args = sys.argv[1:]
    only: list[str] = []
    codes_only: list[str] = []
    subset = False
    while args and args[0] in ("--only", "--subset", "--codes-only"):
        if args[0] == "--subset":
            subset = True
            args = args[1:]
        else:
            (only if args[0] == "--only" else codes_only).append(args[1])
            args = args[2:]
    paths = args
    runs = [load(p, only, codes_only) for p in paths]
    keys = set(runs[0]).intersection(*runs[1:]) if subset else set().union(*runs)
    if subset:
        print(f"{len(runs[0]) - len(keys)} cases of {paths[0]} are not in every other file")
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
