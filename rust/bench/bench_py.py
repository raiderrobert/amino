"""Measure the Python package on the corpus inputs.

Measures validation of every prefix of every corpus expression (as a user typing it), whole-expression
validation, the length and depth limit cases, engine construction, and evaluation of the eval corpus cases the
implementation can compile. Measures the importable `amino` package's public API under the label given with
--label (default "amino"), and its thin layer over the core, `amino._core`, when it has one. Merges the results
into results/py.json, replacing earlier results with the same labels.

To compare with the pure-Python package from before it moved onto the core, put that package first on the path:

    PYTHONPATH=/path/to/old/python python bench_py.py --label pure-python

Usage: python bench_py.py [--label NAME]
"""

from __future__ import annotations

import argparse
import importlib.util
import json
import platform
import sys
import time
from pathlib import Path

import amino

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
    name = "amino"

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
    name = "amino._core"

    @staticmethod
    def engine(schema: str):
        from amino import _core

        return _core.Engine(schema)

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
    """The eval cases the package can compile as conditions."""
    out = []
    for c in doc["cases"]:
        if "reject" in c:
            continue
        try:
            Host.compile(Host.engine(doc["schema"]), c["expression"])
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
    parser = argparse.ArgumentParser()
    parser.add_argument("--label", default="amino")
    Host.name = parser.parse_args().label
    impls = [Host]
    if importlib.util.find_spec("amino._core") is not None:
        impls.append(Rust)
    path = HERE / "results" / "py.json"
    results = json.loads(path.read_text()) if path.exists() else {"implementations": {}}
    results["python"] = sys.version.split()[0]
    results["machine"] = platform.machine()
    results["implementations"].update({impl.name: bench(impl) for impl in impls})
    path.parent.mkdir(exist_ok=True)
    path.write_text(json.dumps(results, indent=2) + "\n")
    print(json.dumps(results, indent=2))


if __name__ == "__main__":
    main()
