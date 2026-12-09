"""Compare the Python wrapper over amino-core with the current Python host on the same corpus inputs.

Measures validation of every prefix of every corpus expression (as a user typing it), whole-expression
validation, the length and depth limit cases, engine construction, and evaluation of the eval corpus cases both
implementations can compile.
Writes results/py.json. Needs the Python host on PYTHONPATH (../../python) and amino_rs installed.

Usage: PYTHONPATH=../../python python bench_py.py
"""

from __future__ import annotations

import json
import platform
import sys
import time
from pathlib import Path

import amino
import amino_rs

HERE = Path(__file__).resolve().parent
CORPUS = HERE.parents[1] / "spec" / "conformance"


def load(rel: str) -> dict:
    return json.loads((CORPUS / rel).read_text())


def time_loop(fn, min_seconds: float = 0.5) -> float:
    """Mean seconds per call of fn, over at least min_seconds."""
    iters = 0
    start = time.perf_counter()
    now = start
    while now - start < min_seconds:
        fn()
        iters += 1
        now = time.perf_counter()
    return (now - start) / iters


def host_validate(engine: amino.Engine, text: str) -> None:
    try:
        engine.parse(text)
    except Exception:
        pass


class Host:
    name = "python-host"

    @staticmethod
    def engine(schema: str):
        return amino.Engine(schema)

    validate = staticmethod(host_validate)

    @staticmethod
    def compile(engine, text: str):
        return engine.compile([{"id": "q", "rule": text}])

    @staticmethod
    def filter(rule, records) -> list[bool]:
        return ["q" in r.matched for r in rule.eval(records)]


class Rust:
    name = "rust-pyo3"

    @staticmethod
    def engine(schema: str):
        return amino_rs.Engine(schema)

    @staticmethod
    def validate(engine, text: str) -> None:
        engine.validate(text)

    @staticmethod
    def compile(engine, text: str):
        return engine.compile(text)

    @staticmethod
    def filter(rule, records) -> list[bool]:
        return rule.filter(records)


def shared_cases(doc: dict) -> list[dict]:
    """The eval cases both implementations can compile as conditions."""
    out = []
    for c in doc["cases"]:
        if "reject" in c:
            continue
        try:
            Host.compile(Host.engine(doc["schema"]), c["expression"])
            Rust.compile(Rust.engine(doc["schema"]), c["expression"])
        except Exception:
            continue
        out.append(c)
    return out


def bench(impl) -> dict:
    parse_doc = load("parse/standard.json")
    eval_docs = [load(f"eval/{n}.json") for n in ("basic", "missing", "strings", "validation")]
    typed = [
        (parse_doc["schema"], [c["expression"] for c in parse_doc["cases"] if not c["expression"].startswith("@")]),
        (eval_docs[0]["schema"], [c["expression"] for c in eval_docs[0]["cases"]]),
    ]
    engines = [impl.engine(s) for s, _ in typed]
    prefixes = [(i, e[: k + 1]) for i, (_, exprs) in enumerate(typed) for e in exprs for k in range(len(e))]
    validate = impl.validate

    def sweep() -> None:
        for i, p in prefixes:
            validate(engines[i], p)

    for _ in range(3):
        sweep()
    sweep_s = time_loop(sweep, 2.0)
    single = []
    for _ in range(3):
        for i, p in prefixes:
            s = time.perf_counter_ns()
            validate(engines[i], p)
            single.append((time.perf_counter_ns() - s) / 1000)
    single.sort()
    whole = [(i, e) for i, (_, exprs) in enumerate(typed) for e in exprs]

    def whole_pass() -> None:
        for i, e in whole:
            validate(engines[i], e)

    whole_s = time_loop(whole_pass)
    long = "score > 1" + " " * (10000 - 9)
    deep = "(" * 100 + "score > 1" + ")" * 100
    long_s = time_loop(lambda: validate(engines[0], long))
    deep_s = time_loop(lambda: validate(engines[0], deep))
    construct_s = time_loop(lambda: impl.engine(parse_doc["schema"]))

    pairs = 0
    rules = []
    for doc in eval_docs:
        e = impl.engine(doc["schema"])
        for c in shared_cases(doc):
            rules.append((impl.compile(e, c["expression"]), doc["records"]))
            pairs += len(doc["records"])

    def eval_pass() -> None:
        for rule, records in rules:
            impl.filter(rule, records)

    eval_s = time_loop(eval_pass)
    big = eval_docs[0]["records"] * 100
    big_engine = impl.engine(eval_docs[0]["schema"])
    big_rule = impl.compile(big_engine, "score > 40 and active = true or name contains 'ob'")
    big_s = time_loop(lambda: impl.filter(big_rule, big))
    out = {
        "keystrokes": len(prefixes),
        "keystrokeMeanUs": sweep_s * 1e6 / len(prefixes),
        "keystrokeP50Us": single[len(single) // 2],
        "keystrokeP99Us": single[int(len(single) * 0.99)],
        "keystrokeMaxUs": single[-1],
        "wholeExpressionMeanUs": whole_s * 1e6 / len(whole),
        "long10000Us": long_s * 1e6,
        "deep100Us": deep_s * 1e6,
        "engineConstructUs": construct_s * 1e6,
        "evalCorpusUsPerRecordExpression": eval_s * 1e6 / pairs,
        "eval1200RecordsMs": big_s * 1e3,
    }
    if impl is Rust:
        loaded = big_engine.load(big)
        out["eval1200LoadedMs"] = time_loop(lambda: big_rule.filter(loaded)) * 1e3
        out["load1200Ms"] = time_loop(lambda: big_engine.load(big)) * 1e3
    return out


def main() -> None:
    results = {
        "python": sys.version.split()[0],
        "machine": platform.machine(),
        "implementations": {impl.name: bench(impl) for impl in (Host, Rust)},
    }
    (HERE / "results").mkdir(exist_ok=True)
    (HERE / "results" / "py.json").write_text(json.dumps(results, indent=2) + "\n")
    print(json.dumps(results, indent=2))


if __name__ == "__main__":
    main()
