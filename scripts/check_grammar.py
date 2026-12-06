#!/usr/bin/env -S uv run --script
# /// script
# requires-python = ">=3.10"
# dependencies = ["pe==0.6.0"]
# ///
"""Check the conformance corpus against the normative grammars.

Builds parsers from spec/grammar/rules.peg and spec/grammar/schema.peg with
the pinned `pe` PEG library and runs every case in spec/conformance against
them, as SPEC.md section 3.3 requires:

- every accepted schema text, every schema of a parse or eval file, and every
  schema text of a semantic reject case parses under schema.peg;
- every accepted expression, every expression of an eval case, and every
  expression of a semantic reject case parses under rules.peg;
- every other reject case fails to parse;
- every reject case whose error is neither ``syntax`` nor ``schema_parse`` is
  marked ``"semantic": true``;
- rules defined in both grammar files have identical definitions.

Exit status is 0 when every check passes and 1 otherwise.

Usage: uv run --script scripts/check_grammar.py [--verbose]
"""

from __future__ import annotations

import argparse
import json
import re
import sys
from pathlib import Path

import pe

ROOT = Path(__file__).resolve().parents[1]
GRAMMAR = ROOT / "spec" / "grammar"
CORPUS = ROOT / "spec" / "conformance"
SYNTAX_CODES = {"syntax", "schema_parse"}


def expand(expression: str) -> str:
    """Expand the corpus macros defined in spec/conformance/README.md."""
    if expression.startswith("@deep:"):
        depth = int(expression.split(":", 1)[1])
        return "(" * depth + "score > 1" + ")" * depth
    if expression.startswith("@long:"):
        length = int(expression.split(":", 1)[1])
        return "score > 1" + " " * (length - len("score > 1"))
    return expression


def definitions(text: str) -> dict[str, str]:
    """Map each rule name in a PEG file to its whitespace-normalised definition.

    The grammar files use whole-line comments only, so a line that starts
    with ``#`` is a comment and every other line belongs to a rule.
    """
    rules: dict[str, str] = {}
    current: str | None = None
    for line in text.splitlines():
        if not line.strip() or line.lstrip().startswith("#"):
            continue
        match = re.match(r"^([A-Za-z_][A-Za-z0-9_]*)\s*<-\s*(.*)$", line)
        if match:
            current = match.group(1)
            rules[current] = match.group(2).strip()
        elif current is not None:
            rules[current] += " " + line.strip()
    return {name: " ".join(body.split()) for name, body in rules.items()}


def compile_grammar(path: Path) -> pe.Parser:
    """Compile a PEG file with no implicit whitespace skipping."""
    return pe.compile(path.read_text(), parser="machine", ignore=None, flags=pe.NONE)


def parses(parser: pe.Parser, text: str) -> bool:
    return parser.match(text, flags=pe.NONE) is not None


class Report:
    def __init__(self, verbose: bool) -> None:
        self.verbose = verbose
        self.failures: list[str] = []
        self.checked = 0

    def check(self, ok: bool, label: str, detail: str) -> None:
        self.checked += 1
        if ok:
            if self.verbose:
                print(f"ok    {label}")
            return
        self.failures.append(f"{label}: {detail}")
        print(f"FAIL  {label}: {detail}")


def check_shared_rules(report: Report) -> None:
    rules = definitions((GRAMMAR / "rules.peg").read_text())
    schema = definitions((GRAMMAR / "schema.peg").read_text())
    for name in sorted(set(rules) & set(schema)):
        report.check(
            rules[name] == schema[name],
            f"grammar::{name}",
            f"defined differently in rules.peg ({rules[name]}) and schema.peg ({schema[name]})",
        )


def check_reject(report: Report, parser: pe.Parser, label: str, text: str, case: dict) -> None:
    error = case.get("error")
    semantic = case.get("semantic", False)
    if error not in SYNTAX_CODES and not semantic:
        report.check(False, label, f'error "{error}" is decided outside the grammar; mark the case "semantic": true')
        return
    if semantic:
        report.check(parses(parser, text), label, "marked semantic, so the grammar must accept it, but it does not")
    else:
        report.check(not parses(parser, text), label, f"expected a {error} rejection, but the grammar accepts it")


def check_parse_files(report: Report, rules: pe.Parser, schema: pe.Parser) -> None:
    for path in sorted((CORPUS / "parse").glob("*.json")):
        doc = json.loads(path.read_text())
        report.check(parses(schema, doc["schema"]), f"parse/{path.name}::schema", "schema does not parse")
        for case in doc["cases"]:
            label = f"parse/{path.name}::{case['name']}"
            text = expand(case["expression"])
            if case["expect"] == "accept":
                report.check(parses(rules, text), label, "expected accept, but the grammar rejects it")
            else:
                check_reject(report, rules, label, text, case)


def check_eval_files(report: Report, rules: pe.Parser, schema: pe.Parser) -> None:
    for path in sorted((CORPUS / "eval").glob("*.json")):
        doc = json.loads(path.read_text())
        report.check(parses(schema, doc["schema"]), f"eval/{path.name}::schema", "schema does not parse")
        for case in doc["cases"]:
            label = f"eval/{path.name}::{case['expression']}"
            report.check(parses(rules, case["expression"]), label, "expression does not parse")


def check_schema_files(report: Report, schema: pe.Parser) -> None:
    for path in sorted((CORPUS / "schema").glob("*.json")):
        doc = json.loads(path.read_text())
        for case in doc["cases"]:
            label = f"schema/{path.name}::{case['name']}"
            if case["expect"] == "accept":
                report.check(parses(schema, case["schema"]), label, "expected accept, but the grammar rejects it")
            else:
                check_reject(report, schema, label, case["schema"], case)


def main() -> int:
    """Run every check and print a summary."""
    args = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    args.add_argument("--verbose", "-v", action="store_true", help="print passing checks too")
    verbose = args.parse_args().verbose

    report = Report(verbose)
    rules = compile_grammar(GRAMMAR / "rules.peg")
    schema = compile_grammar(GRAMMAR / "schema.peg")
    check_shared_rules(report)
    check_parse_files(report, rules, schema)
    check_eval_files(report, rules, schema)
    check_schema_files(report, schema)

    if report.failures:
        print(f"{len(report.failures)} of {report.checked} grammar checks failed")
        return 1
    print(f"all {report.checked} grammar checks passed (pe {pe_version()})")
    return 0


def pe_version() -> str:
    from importlib.metadata import version

    return version("pe")


if __name__ == "__main__":
    sys.exit(main())
