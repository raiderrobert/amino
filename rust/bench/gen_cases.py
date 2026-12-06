"""Generate inputs for the cross-wrapper differential check and the benchmarks.

Writes one JSON file with a schema, expressions (every corpus expression plus seeded random edits of them, and
inputs aimed at the host boundary: astral characters, lone surrogates, large numbers), and records.

Usage: python gen_cases.py out.json
"""

from __future__ import annotations

import json
import random
import sys
from pathlib import Path

CORPUS = Path(__file__).resolve().parents[2] / "spec" / "conformance"

PATTERNS = {
    "p_code": "[A-Z]{2}[0-9]+",
    "p_word": "\\p{Lu}\\p{Ll}*",
    "p_line": ".{0,5}",
    "p_alt": "(ab|cd)*e?",
    "p_class": "[^\\p{N}\\-]+",
    "p_symbol": "\\P{L}*\\p{So}",
    "p_other": "\\p{C}?[\\p{Cn}\\p{Co}]*",
    "p_range": "[a-cu-z]{1,3}|\\.\\|",
}

PATTERN_VALUES = [
    "",
    "AB",
    "AB1",
    "ab12",
    "ZZ0099",
    "\u00c9a",
    "\u01c5x",
    "Ab\n",
    "abcde",
    "abcdef",
    "a\rb",
    "\U0001f600",
    "x\U0001f600",
    "\u0661\u0662",
    "x-y",
    "xy",
    "\u216b",
    "\u0378",
    "\ue000",
    "\U0001fae8",
    "\U0001fac6",
    "\U00016d40",
    "\U000323af",
    "abab",
    "cde",
    "e",
    "abce",
    "\\u",
    ".|",
    "a\\u",
    "\u00ad",
    "z",
]

SCHEMA = "\n".join(
    [
        "score: Int",
        "ratio: Float",
        "name: Str",
        "active: Bool",
        "internal: Bool",
        "tags: List[Str]",
        "contact: email",
        "struct Meta { tier: Int {min: 1} }",
        "meta: Meta",
        "nick: Str? {maxLength: 3}",
        "lower: (s: Str) -> Str",
    ]
    + [f"{name}: Str? {{pattern: '{pattern}'}}" for name, pattern in PATTERNS.items()]
)

TOKENS = [
    "score",
    "ratio",
    "name",
    "active",
    "internal",
    "tags",
    "contact",
    "meta.tier",
    "nick",
    "lower(name)",
    "f(1)",
    "and",
    "or",
    "not",
    "in",
    "not in",
    "contains",
    "true",
    "false",
    "=",
    "!=",
    "<",
    ">",
    "<=",
    ">=",
    "(",
    ")",
    "[",
    "]",
    ",",
    "'x'",
    "''",
    "'\U0001f600'",
    "1",
    "-1",
    "2.5",
    "9223372036854775808",
    "1e3",
    "\U0001f600",
    "\t",
]

BOUNDARY = [
    "name = '\U0001f600' and nonsense",
    "'\U0001f600\U0001f600' = name and missing",
    "name = 'café' or score >",
    "name = '\ud800'",
    "\udfff",
    "name contains '\U0010ffff'",
    "score = -9223372036854775808",
    "score = 9223372036854775807",
    "score = 99999999999999999999999",
    "ratio > 1" + "0" * 400 + ".5",
    "ratio > 0." + "0" * 400 + "1",
    "nick = 'ééé'",
    "p_word = 'Éa' or p_code contains 'Z'",
]


def corpus_expressions() -> list[str]:
    out = []
    for kind in ("parse", "eval"):
        for path in sorted((CORPUS / kind).glob("*.json")):
            for case in json.loads(path.read_text())["cases"]:
                e = case.get("expression", "@")
                if not e.startswith("@"):
                    out.append(e)
    return out


def mutate(rng: random.Random, text: str) -> str:
    chars = list(text)
    for _ in range(rng.randint(1, 3)):
        at = rng.randint(0, len(chars))
        op = rng.randrange(3)
        tok = list(rng.choice(TOKENS) + rng.choice(["", " ", " "]))
        if op == 0 and at < len(chars):
            del chars[at]
        elif op == 1 and at < len(chars):
            chars[at : at + 1] = tok
        else:
            chars[at:at] = tok
    return "".join(chars)


def records(rng: random.Random, n: int) -> list[dict]:
    names = ["alice", "bob", "O'Neil", "\U0001f600", "café", "", "zed"]
    out = []
    for i in range(n):
        r: dict = {"id": i}
        if rng.random() > 0.05:
            r["score"] = rng.choice([0, 1, 5, 42, 100, -7, 2**53 + 1, 5.0, 2.5, "5", True, None])
        if rng.random() > 0.05:
            r["ratio"] = rng.choice([0.0, 0.5, 1, 2.5, -0.0, 1e308, "x", None])
        r["name"] = rng.choice([*names, None, 3])
        r["active"] = rng.choice([True, False, None, 1])
        r["internal"] = rng.choice([True, False])
        r["tags"] = rng.choice([[], ["a"], ["a", "b"], ["a", 1], None])
        r["contact"] = rng.choice(["a@b.co", "not-an-email", "x@y.z", None])
        r["meta"] = rng.choice([{"tier": 1}, {"tier": 0}, {"tier": "2"}, {}, None, 5])
        if rng.random() > 0.5:
            r["nick"] = rng.choice(["ab", "abcd", "ééé", None])
        for name in PATTERNS:
            if rng.random() > 0.2:
                r[name] = rng.choice(PATTERN_VALUES)
        out.append(r)
    return out


def main() -> None:
    rng = random.Random(20261206)
    base = corpus_expressions()
    mutated = [mutate(rng, rng.choice(base)) for _ in range(5000)]
    exprs = base + BOUNDARY + mutated
    doc = {
        "schema": SCHEMA,
        "expressions": exprs,
        "records": records(rng, 500),
        "eval_expressions": [e for e in base if "lower" not in e and "f(" not in e]
        + [f"{name} != '~none~'" for name in PATTERNS],
    }
    Path(sys.argv[1]).write_text(json.dumps(doc))


if __name__ == "__main__":
    main()
