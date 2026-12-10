# Conformance Corpus

This corpus is the executable part of the Amino specification. [`../SPEC.md`](../SPEC.md) is the normative text and [`../grammar/`](../grammar/) holds the normative grammars. Every host runs every case here; SPEC.md §3 defines what conforming means for each role.

No implementation decides what a case should say, including the reference implementation. When a host and a case disagree, the host has a bug or SPEC.md has a gap. A gap is fixed in SPEC.md first, in the same pull request as the case; a case is never changed to match a host without that. A host that fails a case records an expected failure in the case's `xfail` map, with a reason, until it is fixed (SPEC.md §3.4).

An expected failure records a known gap. A case without one shows that the host passes that case, not that it meets every requirement the corpus does not test.

## Files

- `schema/*.json`: is a schema text accepted, or rejected with which error?
- `parse/*.json`: is an expression accepted against a schema and an operator set, with what result type, or rejected with which error?
- `eval/*.json`: given a schema, records, and expressions, what is each expression's outcome for each record? Every SQL target must select the same rows (SPEC.md §10.1).

Each file is self-contained, so a host can run one file in isolation.

## Fields common to every case

- `xfail`, if present, maps a host name (`python`, `go`, `typescript`, `rust`), or a host name and SQL target joined by `/` (`python/postgres`, `python/clickhouse`), to the reason that host or target fails the case today. A host whose name is in the map treats the case as an expected failure, and its runner fails when the case passes, so the marker comes off when the host is fixed. Every host not in the map must pass the case.
- `grammar`, on every reject case, is `accept` when the text is well formed and `reject` when it is not. A reject case with `"grammar": "accept"` is semantic: a rule outside the grammar rejects it, such as an unknown field, a type mismatch, or an out-of-range literal. A limit can reject text either way. See SPEC.md §3.3.

## Schema case format

```json
{
  "cases": [
    {"name": "optional field", "schema": "email: Str?", "expect": "accept"},
    {"name": "two declarations on one line", "schema": "a: Int b: Str", "expect": "reject", "error": "schema_parse", "grammar": "reject",
     "xfail": {"python": "accepts several declarations on one line"}},
    {"name": "unknown type", "schema": "a: Nope", "expect": "reject", "error": "schema_validation", "grammar": "accept"}
  ]
}
```

- `expect` is `accept` or `reject`.
- `error` on a reject is `schema_parse` or `schema_validation` (SPEC.md §11).
- The schema is loaded into an engine with only the built-in custom types (SPEC.md §5.7).

## Schema export

A host that exports schemas checks SPEC.md §5.10 on every schema the corpus accepts: each accepted schema case, and the schema of each parse and eval file with the file's custom types. For each, the export must load into an engine with the same custom types; exporting that engine's schema must give the same text; and, for a parse or eval file, every case must give its expected result against the engine loaded from the export, which shows that the export denotes the same schema.

## Custom types

A parse or eval file may register custom types (SPEC.md §5.7) with the file's engine, listed in a file-level `types` field. Each entry has a `name`, a `base` (`Int`, `Float`, `Str`, or `Bool`), and a `validator` naming a corpus test validator, which every runner that evaluates implements:

- `accept`, for any base, accepts every value.
- `true_only`, for a `Bool` base only, accepts only the value `true`.

Parse cases never invoke a validator, so a runner that only parses may register any validator. A type's name is a name that is not a reserved word, a primitive type name, a reserved type name, or a built-in custom type, and is unique in its file, since a file cannot express a refused registration.

```json
"types": [{"name": "switch", "base": "Bool", "validator": "accept"}]
```

## Parse case format

```json
{
  "schema": "score: Int\nname: Str\nprecedes: (s: Str) -> Bool",
  "operators": {
    "preset": "standard",
    "custom": [
      {"token": "precedes", "fixity": "infix", "binding_power": 40, "associativity": "none", "input_types": ["Str", "Str"], "result_type": "Bool"}
    ]
  },
  "cases": [
    {"name": "int comparison", "expression": "score > 5", "expect": "accept", "type": "Bool"},
    {"name": "unknown field", "expression": "missing > 5", "expect": "reject", "error": "unknown_field", "grammar": "accept"},
    {"name": "chained comparison", "expression": "score > 1 = true", "expect": "reject", "error": "syntax", "grammar": "reject",
     "xfail": {"go": "its parser makes comparisons left-associative, so the chain parses"}}
  ]
}
```

- `operators`, if present at file level, is a preset name (`standard` or `minimal`), a list of built-in operator tokens, or an object with a `preset` and a list of `custom` operator definitions (SPEC.md §6.4, §6.5). Default `standard`. A custom definition has the properties of SPEC.md §6.5; `associativity` is omitted for a prefix operator. Parse cases never evaluate a custom operator, so a runner registers it with a placeholder implementation. The grammar check builds the derived grammar of every file with custom operators, and requires its operator set to have at most 8 distinct binding powers, the four built-in ones included, since SPEC.md §6.6 lets a host refuse more.
- `expect` is `accept` or `reject`.
- `type` on an accept is the result type (SPEC.md §7.6).
- `error` on a reject is an expression error code from SPEC.md §11.
- `expression_text` replaces `expression` for text that JSON cannot carry, such as an unpaired surrogate or bytes that are not UTF-8. It has a `utf16` form, a list of UTF-16 code units, and a `utf8` form, the bytes as a hexadecimal string, which may be invalid UTF-8. A host whose strings are UTF-16 or code points (TypeScript, Python) builds the text from `utf16`; a host whose strings are bytes (Go, Rust) builds it from `utf8`. A case without the form a host needs does not apply to that host. These cases live in `parse/non-scalar.json`, so every other file loads with any standard JSON library.
- `expression` may be a macro, for inputs too long to write out. The host expands it before parsing:
  - `@deep:N` is `N` opening parentheses, `score > 1`, and `N` closing parentheses. Its nesting depth is `N` (SPEC.md §6.6). `@deep:N:TEXT` puts `TEXT` in place of `score > 1`.
  - `@open:N:TEXT` is `N` opening parentheses followed by `TEXT`, with no closing parentheses.
  - `@long:N` is `score > 1` followed by spaces, `N` octets long in all. `@long:N:TEXT` ends with `TEXT`, still `N` octets in all.

## Eval case format

```json
{
  "schema": "id: Int\nscore: Int?\nname: Str\nboom: (x: Int) -> Int",
  "functions": {"boom": "fail"},
  "records": [
    {"id": 1, "score": 10, "name": "alice"},
    {"id": 2, "name": "bob"},
    {"id": 3, "score": "ten", "name": "carol"}
  ],
  "nonconforming": [3],
  "cases": [
    {"expression": "score > 5", "matches": [1], "unknown": [2, 3]},
    {"expression": "boom(score) > 0", "matches": [], "unknown": [2, 3], "error": [1]},
    {"expression": "score", "reject": "type_mismatch"}
  ]
}
```

- Every record has an integer `id`.
- `matches` is the sorted list of ids whose outcome is true (SPEC.md §9.8). `unknown` and `error`, when present, list the ids whose outcome is unknown or error; every other id's outcome is false. Every host checks `matches`. A host that reports outcomes (SPEC.md §9.7) also checks `unknown` and `error`; the Rust core and the Python, TypeScript, and Go hosts do.
- `reject`, instead of the outcome lists, means that asking whether the expression matches must be rejected with that code (SPEC.md §9.8).
- `sql: "unsupported"` means a SQL target must refuse to compile the expression (SPEC.md §10.4, §10.5). In a corpus run each leaf field path of primitive or custom type maps to a column named with its segments joined by `_`, struct and list fields have no column of their own, and no function is configured for SQL. A SQL target also refuses every `reject` case.
- `functions` maps schema-declared functions to corpus test functions, which every runner implements:
  - `fail` fails on every call.
  - `is_null` takes one argument and returns true when it is null, and false otherwise.
  - `is_negative_zero` takes one `Float` argument and returns true when it is negative zero, and false otherwise.
  - `negative_zero` takes no arguments and returns negative zero.
- `nonconforming` lists the ids of records that do not conform to the schema. They test record validation. A SQL target leaves them out (SPEC.md §10.1).
- Records are validated in loose mode (SPEC.md §8.5).
- Records may omit optional fields or set them to null; both are missing (SPEC.md §9.2).
- `record_text`, at file level, sets record fields to text that JSON cannot carry, with the same `utf16` and `utf8` forms as `expression_text`: each entry names a record `id` and a `field`. Only `eval/non-scalar.json` uses it.
- A runner reads record numbers without loss: `9007199254740993` and `9223372036854775807` reach the host as written, and `1e400` reaches it as a number too large for binary64. Go's runner uses `json.Decoder.UseNumber`; the Rust runner reads the corpus with `serde_json` and `arbitrary_precision`, and records with the core's own JSON reader; the TypeScript runner reads integers outside the safe range as `bigint` from their source text.

## Grammar check

`just check-spec`, or `uv run --locked --script scripts/check_grammar.py` from the repository root, checks every file's fields and runs every case against the PEG grammars with a pinned PEG library. Accepted texts must parse; a reject case's text must parse exactly when its `grammar` field says `accept`. A change to the grammars or the corpus is not complete until this passes.

## Running against hosts and targets

- Rust (the reference implementation): `cd rust && just conformance`. It checks every eval case's `unknown` and `error` lists as well as `matches`.
- Python: `cd python && uv run pytest tests/test_conformance.py`
- Go: `cd go && go test -run Conformance ./...`
- TypeScript: `cd rust && just build-wasm`, then `cd typescript && pnpm test`. It runs the corpus through each of the package's three entry points.
- Python's SQL targets: `just db-up`, then `cd python && uv run pytest tests/integration/test_sql_corpus.py`. This runs the eval cases through Postgres and ClickHouse over each file's conforming records, and checks that every `sql: "unsupported"` and `reject` case fails to compile; those compile checks run without a database.
- Go's SQL targets: `cd go && go test -run TestCorpusUnsupported ./backend/` checks the compile half only: every `sql: "unsupported"` and `reject` case must fail to compile. Comparing selected rows needs a database driver, which the Go module does not depend on yet.

Each runner reads this directory directly; the corpus is never copied.

A new host joins by running every case from the start. It adds its name to the `xfail` map of each case it fails, with a reason, and works toward having none.

## Adding cases

1. Write the rule in SPEC.md, or find the section that already states it.
2. Add cases that fail on any behavior other than the rule. Give every reject case a `grammar` field.
3. Run the grammar check.
4. Run each host and SQL target. For each that fails, add its name and the reason to the case's `xfail` map.

A new kind of rejection gets a code in SPEC.md §11 before any host reports it.
