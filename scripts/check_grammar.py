#!/usr/bin/env -S uv run --script
# /// script
# requires-python = ">=3.10"
# dependencies = ["pe==0.6.0"]
# ///
"""Check the conformance corpus against the normative grammars.

Builds parsers from spec/grammar/rules.peg and spec/grammar/schema.peg with
the pinned `pe` PEG library and runs every case in spec/conformance against
them, as SPEC.md section 3.3 requires:

- every corpus file and case has the fields spec/conformance/README.md
  defines, with known values;
- every accepted text, every schema of a parse or eval file, and every
  expression of an eval case parses;
- every reject case parses exactly when its ``grammar`` field is ``accept``;
- a reject case whose error is decided by typing or schema validation has
  ``"grammar": "accept"``;
- text that is not a sequence of Unicode scalar values never parses;
- the grammar that SPEC.md section 6.5 derives for the standard operator set
  is rules.peg, and a parse file that declares custom operators is checked
  against the grammar derived for its operator set;
- rules defined in both grammar files have identical definitions.

Exit status is 0 when every check passes and 1 otherwise.

Usage: uv run --script scripts/check_grammar.py [--verbose]
"""

from __future__ import annotations

import argparse
import json
import re
import sys
from dataclasses import dataclass
from importlib.metadata import version
from pathlib import Path

import pe

ROOT = Path(__file__).resolve().parents[1]
GRAMMAR = ROOT / "spec" / "grammar"
CORPUS = ROOT / "spec" / "conformance"

HOSTS = {"python", "go", "typescript", "rust"}
SCHEMA_CODES = {"schema_parse", "schema_validation"}
EXPRESSION_CODES = {
    "syntax",
    "length_exceeded",
    "depth_exceeded",
    "unknown_field",
    "unknown_function",
    "unknown_operator",
    "type_mismatch",
}
TYPING_CODES = {"unknown_field", "unknown_function", "unknown_operator", "type_mismatch", "schema_validation"}
TEST_FUNCTIONS = {"fail", "is_null", "is_negative_zero", "negative_zero"}
TEST_VALIDATORS = {"accept", "true_only"}
BASE_TYPES = {"Int", "Float", "Str", "Bool"}
UNREGISTRABLE_TYPES = BASE_TYPES | {"List", "Date", "Time", "DateTime", "Duration", "ipv4", "ipv6", "cidr", "email", "uuid"}
KEYWORDS = {"and", "contains", "false", "in", "not", "or", "true"}
BUILTIN_BINDING_POWERS = {10, 20, 30, 40}
MOST_BINDING_POWERS = 8
REPLACED_RULES = ("expression", "or_expr", "and_expr", "not_expr", "cmp_expr", "cmp_op")


@dataclass(frozen=True)
class Operator:
    """One operator definition, as SPEC.md section 6.5 describes it."""

    token: str
    fixity: str
    binding_power: int
    associativity: str


BUILT_IN = [
    Operator("or", "infix", 10, "left"),
    Operator("and", "infix", 20, "left"),
    Operator("not", "prefix", 30, "none"),
    Operator("=", "infix", 40, "none"),
    Operator("!=", "infix", 40, "none"),
    Operator("<", "infix", 40, "none"),
    Operator(">", "infix", 40, "none"),
    Operator("<=", "infix", 40, "none"),
    Operator(">=", "infix", 40, "none"),
    Operator("in", "infix", 40, "none"),
    Operator("not in", "infix", 40, "none"),
    Operator("contains", "infix", 40, "none"),
]
BUILT_IN_NAMES = {"or": "OR", "and": "AND", "not": "NOT", "in": "IN", "not in": "NOT_IN", "contains": "CONTAINS"}
STANDARD_LEVELS = {10: "or_expr", 20: "and_expr", 30: "not_expr", 40: "cmp_expr"}
SYMBOL_ALPHABET = set("!#&;<=>\\^|~")


def expand(expression: str) -> str:
    """Expand the corpus macros defined in spec/conformance/README.md."""
    if not expression.startswith("@"):
        return expression
    name, _, rest = expression[1:].partition(":")
    count, _, text = rest.partition(":")
    n = int(count)
    if name == "deep":
        return "(" * n + (text or "score > 1") + ")" * n
    if name == "open":
        return "(" * n + text
    if name == "long":
        head = "score > 1"
        pad = n - len(head.encode()) - len(text.encode())
        return head + " " * pad + text
    raise ValueError(f"unknown macro {expression!r}")


def built_text(form: dict) -> str | None:
    """Build the text of an ``expression_text`` or ``record_text`` entry.

    The UTF-16 form gives a string that may hold unpaired surrogates, as a
    host with UTF-16 strings would receive it. Without it, the UTF-8 form is
    decoded, and bytes that are not valid UTF-8 give None: no text.
    """
    if "utf16" in form:
        raw = b"".join(unit.to_bytes(2, "little") for unit in form["utf16"])
        return raw.decode("utf-16-le", "surrogatepass")
    try:
        return bytes.fromhex(form["utf8"]).decode("utf-8")
    except UnicodeDecodeError:
        return None


def case_text(case: dict) -> str | None:
    """The expression text of a parse case, from ``expression`` or ``expression_text``."""
    if "expression_text" in case:
        return built_text(case["expression_text"])
    return expand(case["expression"])


def normalise(body: str) -> str:
    """Collapse whitespace in a PEG definition outside literals and classes."""
    out: list[str] = []
    i = 0
    while i < len(body):
        ch = body[i]
        if ch in "'\"[":
            close = "]" if ch == "[" else ch
            j = i + 1
            while j < len(body) and body[j] != close:
                j += 2 if body[j] == "\\" else 1
            out.append(body[i : j + 1])
            i = j + 1
        elif ch.isspace():
            while i < len(body) and body[i].isspace():
                i += 1
            out.append(" ")
        else:
            out.append(ch)
            i += 1
    return "".join(out).strip()


def definitions(text: str) -> dict[str, str]:
    """Map each rule name in a PEG file to its normalised definition.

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
            rules[current] = match.group(2)
        elif current is not None:
            rules[current] += " " + line.strip()
    return {name: normalise(body) for name, body in rules.items()}


def is_symbol(token: str) -> bool:
    return not re.match(r"[A-Za-z_]", token)


def render_token(op: Operator, all_tokens: set[str], same_choice: set[str]) -> str:
    """Write one operator token as SPEC.md section 6.5 says."""
    if op.token in BUILT_IN_NAMES:
        return BUILT_IN_NAMES[op.token]
    if not is_symbol(op.token):
        tail = " !'('" if op.fixity == "prefix" else ""
        return f"'{op.token}' !id_cont{tail}"
    rendered = "'" + op.token.replace("\\", "\\\\") + "'"
    for other in sorted(all_tokens):
        if is_symbol(other) and other != op.token and other.startswith(op.token) and other not in same_choice:
            rendered += " !'" + other[len(op.token) :].replace("\\", "\\\\") + "'"
    return rendered


def choice(ops: list[Operator], all_tokens: set[str]) -> str:
    """Order a level's tokens: symbols longest first, then keywords, not in before in."""
    symbols = sorted((o for o in ops if is_symbol(o.token)), key=lambda o: -len(o.token))
    keywords = [o for o in ops if not is_symbol(o.token)]
    keywords.sort(key=lambda o: 0 if o.token == "not in" else 1)
    ordered = symbols + keywords
    tokens = {o.token for o in ordered}
    return " / ".join(render_token(o, all_tokens, tokens) for o in ordered)


def derive(custom: list[Operator]) -> dict[str, str]:
    """The rules SPEC.md section 6.5 derives for the standard set plus `custom`."""
    seen: dict[tuple[str, str], Operator] = {(o.token, o.fixity): o for o in BUILT_IN}
    for op in custom:
        key = (op.token, op.fixity)
        if key in seen:
            prior = seen[key]
            if (prior.binding_power, prior.associativity) != (op.binding_power, op.associativity):
                raise ValueError(f"operator_conflict: {op.token} differs from an earlier definition")
            continue
        seen[key] = op
    ops = list(seen.values())
    powers = sorted({o.binding_power for o in ops})
    for bp in powers:
        level = [o for o in ops if o.binding_power == bp]
        if len({(o.fixity, o.associativity) for o in level}) > 1:
            raise ValueError(f"operator_conflict: mixed fixity or associativity at binding power {bp}")
    all_tokens = {o.token for o in ops}
    names = {bp: STANDARD_LEVELS.get(bp, f"level_{bp}") for bp in powers}
    rules = {"expression": f"s {names[powers[0]]} s eof"}
    for i, bp in enumerate(powers):
        level = [o for o in ops if o.binding_power == bp]
        here = names[bp]
        nxt = names[powers[i + 1]] if i + 1 < len(powers) else "operand"
        alternatives = choice(level, all_tokens)
        op_ref = alternatives
        if len(level) > 1:
            op_rule = "cmp_op" if bp == 40 else f"op_{bp}"
            rules[op_rule] = alternatives
            op_ref = op_rule
        fixity, assoc = level[0].fixity, level[0].associativity
        presence = " / s presence" if bp == 40 else ""
        if fixity == "prefix":
            rules[here] = f"{wrap(op_ref)} s {here} / {nxt}"
        elif assoc == "left":
            rules[here] = f"{nxt} (s {wrap(op_ref)} s {nxt})*"
        elif assoc == "right":
            rules[here] = f"{nxt} (s {wrap(op_ref)} s {here})?"
        else:
            rules[here] = f"{nxt} (s {wrap(op_ref)} s {nxt}{presence})?"
    return {name: normalise(body) for name, body in rules.items()}, names[powers[0]]


def wrap(ref: str) -> str:
    return ref if re.fullmatch(r"[A-Za-z_][A-Za-z0-9_]*", ref) else f"({ref})"


def derived_grammar(base: str, custom: list[Operator]) -> str:
    """Build the full text of the derived grammar for one operator set."""
    rules, top = derive(custom)
    base_rules = definitions(base)
    for name in REPLACED_RULES:
        base_rules.pop(name, None)
    lines = [f"{name} <- {body}" for name, body in rules.items() if name == "expression"]
    lines += [f"{name} <- {body}" for name, body in rules.items() if name != "expression"]
    for name, body in base_rules.items():
        if name in ("group", "arguments"):
            body = re.sub(r"\bor_expr\b", top, body)
        lines.append(f"{name} <- {body}")
    return "\n".join(lines) + "\n"


def compile_grammar(text: str) -> pe.Parser:
    """Compile PEG text with no implicit whitespace skipping."""
    return pe.compile(text, parser="machine", ignore=None, flags=pe.NONE)


def parses(parser: pe.Parser, text: str | None) -> bool:
    """Whether the whole text is well formed; non-scalar text never is."""
    if text is None or any(0xD800 <= ord(ch) <= 0xDFFF for ch in text):
        return False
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


def check_fields(report: Report, label: str, case: dict, codes: set[str], text_key: str) -> bool:
    """Validate one parse or schema case's fields; return whether it is usable."""
    problems = []
    form = case.get(f"{text_key}_text")
    if form is not None:
        if not isinstance(form, dict) or not ({"utf16", "utf8"} & set(form)) or set(form) - {"utf16", "utf8"}:
            problems.append(f"{text_key}_text needs a utf16 list, a utf8 hex string, or both")
    elif not isinstance(case.get(text_key), str):
        problems.append(f"missing {text_key}")
    expect = case.get("expect")
    if expect == "accept":
        if "error" in case or "grammar" in case:
            problems.append("an accept case has no error or grammar")
    elif expect == "reject":
        if case.get("error") not in codes:
            problems.append(f"unknown error {case.get('error')!r}")
        if case.get("grammar") not in ("accept", "reject"):
            problems.append('a reject case needs "grammar": "accept" or "reject"')
        elif case.get("error") in TYPING_CODES and case["grammar"] != "accept":
            problems.append(f"{case['error']} is decided after parsing, so grammar must be accept")
    else:
        problems.append(f"bad expect {expect!r}")
    check_xfail(problems, case)
    report.check(not problems, f"{label}::fields", "; ".join(problems))
    return not problems


def check_xfail(problems: list[str], case: dict) -> None:
    xfail = case.get("xfail", {})
    keys_ok = isinstance(xfail, dict) and all(k.split("/")[0] in HOSTS and k.count("/") <= 1 for k in xfail)
    if not keys_ok or not all(isinstance(v, str) and v for v in xfail.values()):
        problems.append(f"xfail must map host names from {sorted(HOSTS)}, or host/target, to reasons")


def check_case(report: Report, parser: pe.Parser, label: str, text: str, case: dict) -> None:
    if case["expect"] == "accept":
        report.check(parses(parser, text), label, "expected accept, but the grammar rejects it")
    elif case["grammar"] == "accept":
        report.check(parses(parser, text), label, '"grammar": "accept", but the grammar rejects it')
    else:
        report.check(not parses(parser, text), label, '"grammar": "reject", but the grammar accepts it')


def operator_set(report: Report, label: str, doc: dict) -> list[Operator] | None:
    """Read a parse file's custom operators, or None when they are malformed."""
    spec = doc.get("operators", "standard")
    if isinstance(spec, str) or isinstance(spec, list):
        return []
    custom = []
    problems = []
    for d in spec.get("custom", []):
        token, fixity = d.get("token", ""), d.get("fixity")
        assoc = d.get("associativity", "none" if fixity == "prefix" else None)
        if is_symbol(token) and not (1 <= len(token) <= 3 and set(token) <= SYMBOL_ALPHABET):
            problems.append(f"symbol {token!r} is outside the custom operator alphabet")
        if fixity not in ("infix", "prefix") or assoc not in ("left", "right", "none"):
            problems.append(f"bad fixity or associativity for {token!r}")
        if not isinstance(d.get("binding_power"), int) or d["binding_power"] <= 0:
            problems.append(f"bad binding power for {token!r}")
        if not isinstance(d.get("input_types"), list) or not isinstance(d.get("result_type"), str):
            problems.append(f"missing types for {token!r}")
        if not problems:
            custom.append(Operator(token, fixity, d["binding_power"], assoc))
    powers = BUILTIN_BINDING_POWERS | {op.binding_power for op in custom}
    if len(powers) > MOST_BINDING_POWERS:
        problems.append(f"{len(powers)} distinct binding powers, more than the {MOST_BINDING_POWERS} SPEC.md §6.6 promises")
    report.check(not problems, f"{label}::operators", "; ".join(problems))
    return None if problems else custom


def registrable_type_name(name: object) -> bool:
    """Whether SPEC.md section 5.7 lets a host register a custom type with this name in an engine."""
    return (
        isinstance(name, str)
        and re.fullmatch(r"[A-Za-z_][A-Za-z0-9_]*", name) is not None
        and name.lower() not in KEYWORDS
        and name != "struct"
        and name not in UNREGISTRABLE_TYPES
    )


def check_types(report: Report, label: str, doc: dict) -> None:
    """Check a file's custom type registrations, when it has them."""
    types = doc.get("types", [])
    well_formed = isinstance(types, list) and all(
        isinstance(t, dict)
        and set(t) == {"name", "base", "validator"}
        and registrable_type_name(t["name"])
        and t["base"] in BASE_TYPES
        and t["validator"] in TEST_VALIDATORS
        and (t["validator"] != "true_only" or t["base"] == "Bool")
        for t in types
    )
    report.check(
        well_formed and len({t["name"] for t in types}) == len(types),
        f"{label}::types",
        f"each type needs a registrable name unique in the file, a base in {sorted(BASE_TYPES)}, and a validator "
        f"in {sorted(TEST_VALIDATORS)}, with true_only only for a Bool base",
    )


def check_parse_files(report: Report, base: str, standard: pe.Parser, schema: pe.Parser) -> None:
    paths = sorted((CORPUS / "parse").glob("*.json"))
    report.check(bool(paths), "parse", "no parse files")
    for path in paths:
        label = f"parse/{path.name}"
        doc = json.loads(path.read_text())
        report.check(
            isinstance(doc.get("schema"), str) and parses(schema, doc["schema"]),
            f"{label}::schema",
            "schema does not parse",
        )
        check_types(report, label, doc)
        custom = operator_set(report, label, doc)
        if custom is None:
            continue
        parser = standard
        if custom:
            try:
                parser = compile_grammar(derived_grammar(base, custom))
            except (ValueError, pe.Error) as exc:
                report.check(False, f"{label}::derived grammar", str(exc))
                continue
        cases = doc.get("cases", [])
        report.check(bool(cases), label, "no cases")
        for case in cases:
            case_label = f"{label}::{case.get('name')}"
            if check_fields(report, case_label, case, EXPRESSION_CODES, "expression"):
                check_case(report, parser, case_label, case_text(case), case)


def check_eval_files(report: Report, rules: pe.Parser, schema: pe.Parser) -> None:
    paths = sorted((CORPUS / "eval").glob("*.json"))
    report.check(bool(paths), "eval", "no eval files")
    for path in paths:
        label = f"eval/{path.name}"
        doc = json.loads(path.read_text())
        report.check(
            isinstance(doc.get("schema"), str) and parses(schema, doc["schema"]),
            f"{label}::schema",
            "schema does not parse",
        )
        records = doc.get("records", [])
        ids = [r.get("id") for r in records]
        report.check(
            bool(records) and all(isinstance(i, int) for i in ids) and len(set(ids)) == len(ids),
            f"{label}::records",
            "records need unique integer ids",
        )
        check_types(report, label, doc)
        functions = doc.get("functions", {})
        report.check(
            set(functions.values()) <= TEST_FUNCTIONS,
            f"{label}::functions",
            f"test functions are {sorted(TEST_FUNCTIONS)}",
        )
        report.check(
            set(doc.get("nonconforming", [])) <= set(ids), f"{label}::nonconforming", "nonconforming lists unknown ids"
        )
        texts = doc.get("record_text", [])
        report.check(
            all(e.get("id") in ids and isinstance(e.get("field"), str) and ({"utf16", "utf8"} & set(e)) for e in texts),
            f"{label}::record_text",
            "record_text entries need a record id, a field, and a utf16 or utf8 form",
        )
        cases = doc.get("cases", [])
        report.check(bool(cases), label, "no cases")
        for case in cases:
            case_label = f"{label}::{case.get('expression')}"
            problems: list[str] = []
            check_xfail(problems, case)
            if case.get("sql", "unsupported") != "unsupported":
                problems.append('sql, when present, is "unsupported"')
            if "reject" in case:
                if case["reject"] != "type_mismatch" or any(k in case for k in ("matches", "unknown", "error")):
                    problems.append("a reject eval case has reject type_mismatch and no outcome lists")
            else:
                lists = [case.get(k, []) for k in ("matches", "unknown", "error")]
                if "matches" not in case or not all(isinstance(x, list) and set(x) <= set(ids) for x in lists):
                    problems.append("matches, unknown, and error must list record ids")
                elif sum(len(x) for x in lists) != len(set().union(*map(set, lists))):
                    problems.append("an id appears in more than one outcome list")
                elif any(x != sorted(x) for x in lists):
                    problems.append("outcome lists must be sorted")
            report.check(not problems, f"{case_label}::fields", "; ".join(problems))
            report.check(parses(rules, case.get("expression", "")), case_label, "expression does not parse")


def check_schema_files(report: Report, schema: pe.Parser) -> None:
    paths = sorted((CORPUS / "schema").glob("*.json"))
    report.check(bool(paths), "schema", "no schema files")
    for path in paths:
        doc = json.loads(path.read_text())
        cases = doc.get("cases", [])
        report.check(bool(cases), f"schema/{path.name}", "no cases")
        for case in cases:
            label = f"schema/{path.name}::{case.get('name')}"
            if check_fields(report, label, case, SCHEMA_CODES, "schema"):
                check_case(report, schema, label, case["schema"], case)


def check_grammar_files(report: Report, base: str) -> None:
    rules = definitions(base)
    schema = definitions((GRAMMAR / "schema.peg").read_text())
    for name in sorted(set(rules) & set(schema)):
        report.check(
            rules[name] == schema[name],
            f"grammar::{name}",
            f"defined differently in rules.peg ({rules[name]}) and schema.peg ({schema[name]})",
        )
    derived, _ = derive([])
    for name, body in derived.items():
        report.check(
            rules.get(name) == body,
            f"grammar::derived {name}",
            f"SPEC.md 6.5 derives {body!r}, rules.peg has {rules.get(name)!r}",
        )


def main() -> int:
    """Run every check and print a summary."""
    args = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    args.add_argument("--verbose", "-v", action="store_true", help="print passing checks too")
    verbose = args.parse_args().verbose

    report = Report(verbose)
    base = (GRAMMAR / "rules.peg").read_text()
    rules = compile_grammar(base)
    schema = compile_grammar((GRAMMAR / "schema.peg").read_text())
    check_grammar_files(report, base)
    check_parse_files(report, base, rules, schema)
    check_eval_files(report, rules, schema)
    check_schema_files(report, schema)

    if report.failures:
        print(f"{len(report.failures)} of {report.checked} grammar checks failed")
        return 1
    print(f"all {report.checked} grammar checks passed (pe {version('pe')})")
    return 0


if __name__ == "__main__":
    sys.exit(main())
