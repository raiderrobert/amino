"""Compare JSON-lines result files case by case and fail on any difference.

The first file is the reference. Every other file must hold the same cases, except those named by `--skip`, which
must be missing from it and from no file they are not named for: `--skip FILE=CASES` names cases of the reference
that run FILE leaves out, where CASES is a comma-separated list of corpus file prefixes or `file::case` keys. A
duplicate case key in any file, a case missing that is not skipped, a skipped case that is present, and a
comparison with no cases all fail. `--codes-only PREFIX` leaves messages out of the comparison for those corpus
files, where runs build the same text from different forms. `--only PREFIX` compares only those corpus files.

Usage: python compare_results.py [--only P ...] [--codes-only P ...] [--skip FILE=CASES ...] ref.jsonl other.jsonl ...
"""

from __future__ import annotations

import json
import sys


def load(path: str, only: list[str], codes_only: list[str]) -> dict:
    out: dict = {}
    with open(path) as f:
        for line in f:
            if not line.strip():
                continue
            row = json.loads(line)
            if only and not any(row["file"].startswith(p) for p in only):
                continue
            result = row["result"]
            if isinstance(result, dict) and any(row["file"].startswith(p) for p in codes_only):
                result = {k: v for k, v in result.items() if k != "message"}
            key = (row["file"], str(row["case"]))
            if key in out:
                raise SystemExit(f"{path}: duplicate case {key}")
            out[key] = result
    return out


def skipped(key: tuple[str, str], patterns: list[str]) -> bool:
    return any(f"{key[0]}::{key[1]}" == p or ("::" not in p and key[0].startswith(p)) for p in patterns)


def main() -> int:
    args = sys.argv[1:]
    only: list[str] = []
    codes_only: list[str] = []
    skips: dict[str, list[str]] = {}
    while args and args[0] in ("--only", "--codes-only", "--skip"):
        flag, value, args = args[0], args[1], args[2:]
        if flag == "--only":
            only.append(value)
        elif flag == "--codes-only":
            codes_only.append(value)
        else:
            path, _, cases = value.partition("=")
            skips[path] = [c for c in cases.split(",") if c]
    paths = args
    runs = [load(p, only, codes_only) for p in paths]
    reference = runs[0]
    problems = 0
    for path, run in zip(paths[1:], runs[1:], strict=True):
        patterns = skips.get(path, [])
        for key in reference:
            if skipped(key, patterns) and key in run:
                problems += 1
                print(f"{path}: {key} is present but marked skipped")
            elif not skipped(key, patterns) and key not in run:
                problems += 1
                print(f"{path}: {key} is missing")
        for key in run:
            if key not in reference:
                problems += 1
                print(f"{path}: {key} is not in {paths[0]}")
    keys = [k for k in reference if all(k in run for run in runs[1:])]
    if not keys:
        print("no case is in every file")
        return 1
    for key in keys:
        values = [run[key] for run in runs]
        if any(v != values[0] for v in values[1:]):
            problems += 1
            if problems <= 20:
                print(f"DIFF {key}:")
                for p, v in zip(paths, values, strict=True):
                    print(f"  {p}: {json.dumps(v, ensure_ascii=False)}")
    skipped_count = len(reference) - len(keys)
    print(
        f"{len(keys)} cases compared across {len(paths)} runs, {skipped_count} skipped as expected: {problems} problems"
    )
    return 1 if problems else 0


if __name__ == "__main__":
    sys.exit(main())
