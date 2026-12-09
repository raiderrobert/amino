# Security Model

The features amino is built for put an expression box in front of the developer's users, and sometimes in front of the open internet. Safety is therefore a requirement of the language, not an add-on for one feature. This document is the reference for what that requirement covers, what it does not, and where the implementation currently falls short of it. It is requirement 4 of [ADR 005](adr/005-one-language-for-user-written-conditions.md) in full.

## Threat model

An attacker controls the full text of an expression. They may submit as many as they like. They know the schema, or can guess it. They must not be able to:

1. Execute SQL other than the predicate amino constructs from the developer's schema.
2. Execute host-language code other than functions the developer registered.
3. Read fields, tables, or functions the developer did not expose.
4. Make a single expression cost more than a small multiple of its length.

Out of scope: an attacker who controls the schema, the column mapping, or the process. Those are the developer's, and amino trusts them completely.

## Guarantees

Each of these must hold in every host implementation and every target.

### 1. The schema is an allowlist

An expression can reference only fields, functions, and operators the developer declared. Anything else is a parse error. Nothing reaches a target unless every identifier in it resolved against the schema.

### 2. User text never executes

There is no `eval`, no template, no string concatenation of user text into anything executable. On SQL targets every literal is a bound parameter. On in-process targets every literal is a plain value.

### 3. Every byte of emitted SQL came from the developer or is a parameter

The SQL a backend produces is assembled from exactly four sources: quoted identifiers from the schema, column fragments from the developer's mapping, operator tokens from a fixed table in the backend, and placeholders. Function names are emitted only when the schema declares the function. There is no fifth source.

Column mapping values are spliced in verbatim. They are trusted fragments written by the developer, and a developer who puts user input into a column mapping has stepped outside the model.

### 4. Every callable invoked in-process was registered by the developer

Operators dispatch to functions from the operator registry. Function calls dispatch to schema-declared functions with developer-supplied implementations. The decision validator runs developer-registered type validators. There is no other path from expression text to a call.

### 5. No expression can run unboundedly

The language has no loops, recursion, assignment, or user-defined functions. An expression's evaluation cost is linear in its length on the Python target and is one predicate on SQL targets. The parser enforces a maximum expression length and a maximum nesting depth so that parsing itself is bounded.

### 6. An expression means the same thing on every target

If two targets can disagree on a supported expression, a user has been handed a footgun they cannot see. The parity suite in `python/tests/integration/` runs every supported construct through Postgres, ClickHouse, and the Python evaluator and requires identical results. Known divergences are listed below and are treated as defects to close, not quirks to document.

## What amino does not guarantee

- **The safety of a function the developer exposes.** If the schema declares `run_report(name: Str) -> Bool` and the implementation shells out, the attacker can shell out. Amino's contract ends at "only declared functions are callable, with arguments of the declared types."
- **The safety of the surrounding query.** A backend produces a predicate. The developer writes the `SELECT` around it. If that `SELECT` reads from a table the user should not see, the predicate cannot help.
- **Authorization.** Amino decides whether an expression is well-formed against a schema, not whether this user may run it. Exposing different schemas to different users is the developer's job and is the intended way to scope what each can reference.
- **Frontend validation.** A TypeScript validator in the browser is a user-experience feature. The server re-parses every expression, and only the server's parse counts.

## Deployer responsibilities

Always:

- Declare in the schema only the fields and functions this user population should be able to reference. Use separate engines, with separate schemas, for separate trust levels.
- Run the database role that executes backend-produced SQL with the least privilege the query needs. This is defence in depth for guarantee 3, not a substitute for it.
- Treat column mapping values as code. Never derive them from user input.

## Implementation status

### Python

Updated on 2026-12-09, when the package moved onto the Rust core. Parsing, type checking, record validation, and evaluation are the core's, so guarantees 1, 2, 4, and 5 hold as they do there; the SQL targets are still Python code.

| Guarantee | Status | Detail |
|---|---|---|
| 1. Schema is an allowlist | Holds | Unknown fields, functions, and operators are rejected at parse time. |
| 2. User text never executes | Holds | All literals are parameters on SQL targets and values on the Python target. |
| 3. Emitted SQL is developer-sourced or a parameter | Holds | Only declared functions reach a SQL target, and they are emitted by name. SPEC.md §10.4 also wants a target to refuse a function not configured for SQL; the targets do not yet, which is a correctness gap, not an injection path. |
| 4. Only registered callables run | Holds | An undeclared function is a parse error. |
| 5. Bounded cost | Holds | Expressions are capped at 10,000 octets and 100 levels of nesting. The SQL targets render a long `and` or `or` chain without recursing. |
| 6. Same meaning on every target | **Partial** | The corpus runs through Postgres and ClickHouse in CI. Divergences: a call to a declared function is emitted rather than refused; the Postgres target binds the two parameters of `contains` in the wrong order when both operands are literals, and compares a `bigint` parameter with a `double precision` column in floating point; database collation versus code-point comparison. |

### Go

The Go host was written against the corpus after the gaps above were known, and enforces guarantees 1 to 5: undeclared functions and mismatched built-in comparisons are parse errors, expression length and nesting depth are capped by default (10,000 bytes and 100 levels, configurable), truncated input is a `syntax` error rather than a crash, and custom type validators run during record validation. Guarantee 6 is partial: its evaluator does not yet use the three-valued logic for missing values that SPEC.md §9 requires, it compares large integers as float64, and it does not validate struct fields. The `go` entries in the corpus's `xfail` maps list every known gap. Its SQL backends produce the same SQL as Python's, verified by tests that assert the exact strings. It has not yet been run through a parity suite against live databases; that is the next step for it.

### TypeScript

Updated on 2026-12-09, when the npm package moved onto the Rust core compiled to WebAssembly. Parsing, type checking, record validation, and evaluation are the core's, so guarantees 1, 2, 4, and 5 hold as they do there; expressions are capped at 10,000 octets and 100 levels of nesting by default, and the WebAssembly builds refuse a configured depth above 250. Guarantee 6 holds for what the corpus tests: the package passes every case that applies to it. It has no SQL targets, so guarantee 3 does not apply to it. The `browser` entry point matches `pattern` with the browser's backtracking `RegExp`, so it must not evaluate untrusted records on a server (ADR 008). Its `validate()` is the browser-side feedback described under "What amino does not guarantee": a convenience, re-parsed by the server.

## Reporting

This is a one-maintainer project without a security contact yet. Open a GitHub issue. If the report is sensitive, say so in the title without details and the maintainer will arrange a channel.
