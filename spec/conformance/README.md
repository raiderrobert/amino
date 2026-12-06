# Conformance Corpus

This corpus is the executable part of the Amino specification. [`../SPEC.md`](../SPEC.md) is the normative text and [`../grammar/`](../grammar/) holds the normative grammars. Every host runs every case here; SPEC.md §3 defines what conforming means for each role.

No implementation decides what a case should say, including the reference implementation. When a host and a case disagree, the host has a bug or SPEC.md has a gap. A gap is fixed in SPEC.md first, in the same pull request as the case; a case is never changed to match a host without that. A host that fails a case records an expected failure in the case's `xfail` map, with a reason, until it is fixed (SPEC.md §3.4).

## Files

- `schema/*.json`: is a schema text accepted, or rejected with which error?
- `parse/*.json`: is an expression accepted against a schema, with what result type, or rejected with which error?
- `eval/*.json`: given a schema, records, and expressions, which records does each expression match? Every SQL target must select the same rows (SPEC.md §10.1).

Each file is self-contained, so a host can run one file in isolation.

## Fields common to every case

- `xfail`, if present, maps a host name (`python`, `go`, `typescript`) to the reason that host fails the case today. A host whose name is in the map treats the case as an expected failure, and its runner fails when the case passes, so the marker comes off when the host is fixed. Every host not in the map must pass the case.
- `semantic`, on a reject case, is `true` when the grammar alone cannot decide the case: the text is well formed, and a rule outside the grammar rejects it, such as an unknown field, a type mismatch, a limit, or an out-of-range literal. Every reject case whose error is neither `syntax` nor `schema_parse` is semantic. See SPEC.md §3.3.

## Schema case format

```json
{
  "cases": [
    {"name": "optional field", "schema": "email: Str?", "expect": "accept"},
    {"name": "two declarations on one line", "schema": "a: Int b: Str", "expect": "reject", "error": "schema_parse",
     "xfail": {"python": "accepts several declarations on one line"}},
    {"name": "unknown type", "schema": "a: Nope", "expect": "reject", "error": "schema_validation", "semantic": true}
  ]
}
```

- `expect` is `accept` or `reject`.
- `error` on a reject is `schema_parse` or `schema_validation` (SPEC.md §11).
- The schema is loaded into an engine with only the built-in custom types (SPEC.md §5.7).

## Parse case format

```json
{
  "schema": "score: Int\nname: Str",
  "operators": "standard",
  "cases": [
    {"name": "int comparison", "expression": "score > 5", "expect": "accept", "type": "Bool"},
    {"name": "unknown field", "expression": "missing > 5", "expect": "reject", "error": "unknown_field", "semantic": true},
    {"name": "space before (", "expression": "lower (name) = 'x'", "expect": "reject", "error": "syntax",
     "xfail": {"go": "the tokenizer skips the space, so the call parses"}}
  ]
}
```

- `operators`, if present at file level, is the preset: `standard` or `minimal` (SPEC.md §6.4). Default `standard`.
- `expect` is `accept` or `reject`.
- `type` on an accept is the result type (SPEC.md §7.6).
- `error` on a reject is an expression error code from SPEC.md §11. A host whose errors have no code maps the code to its own error classes in its runner.
- `expression` may be a macro, for inputs too long to write out. The host expands it before parsing:
  - `@deep:N` is `N` opening parentheses, `score > 1`, and `N` closing parentheses. Its nesting depth is `N` (SPEC.md §6.6).
  - `@long:N` is `score > 1` followed by spaces, `N` octets long in all.

## Eval case format

```json
{
  "schema": "id: Int\nscore: Int?\nname: Str",
  "records": [
    {"id": 1, "score": 10, "name": "alice"},
    {"id": 2, "name": "bob"}
  ],
  "cases": [
    {"expression": "score > 5", "matches": [1]},
    {"expression": "not (score > 5)", "matches": []}
  ]
}
```

- Every record has an integer `id`.
- `matches` is the sorted list of ids whose records the expression matches (SPEC.md §9.8): it evaluates to true, not false or unknown.
- Records are validated in loose mode (SPEC.md §8.5).
- Records may omit optional fields or set them to null; both are missing (SPEC.md §9.2). Records may break the schema, to test record validation.
- A host with an in-process evaluator runs the cases directly. A host with only SQL targets loads the records into a database, with missing values as NULL, and runs `SELECT id ... WHERE <compiled>`. Records that do not conform to the schema are outside the SQL equivalence requirement (SPEC.md §10.1), so such a host skips files that contain them.

## Grammar check

`just check-spec`, or `uv run --locked --script scripts/check_grammar.py` from the repository root, runs every case against the PEG grammars with a pinned PEG library. Accepted texts must parse; texts rejected with `syntax` or `schema_parse` must not, unless semantic; semantic cases must parse. A change to the grammars or the corpus is not complete until this passes.

## Running against hosts

- Python: `cd python && uv run pytest tests/test_conformance.py`
- Go: `cd go && go test -run Conformance ./...`
- TypeScript: `cd typescript && pnpm test`

Each host's runner reads this directory directly; the corpus is never copied.

## Adding cases

1. Write the rule in SPEC.md, or find the section that already states it.
2. Add cases that fail on any behavior other than the rule. If the case is decided outside the grammar, mark it `"semantic": true`.
3. Run the grammar check.
4. Run each host. For each host that fails, add its name and the reason to the case's `xfail` map.

A new kind of rejection gets a code in SPEC.md §11 before any host reports it.
