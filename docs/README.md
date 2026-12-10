# Amino Documentation

Amino is a small expression language for building features where users write conditions over your data: rules engines, query languages, targeting, policies. It is one fixed grammar with vocabulary from a developer-defined schema, it is safe to accept from untrusted users, it compiles to multiple targets, and it has three host implementations, Python, Go, and TypeScript, and a Rust reference implementation, all held to one specification.

The documents below are ordered so that reading them top to bottom is a sensible path.

## Read first

| Document | What it answers |
|---|---|
| [ADR 005: One Language for User-Written Conditions](adr/005-one-language-for-user-written-conditions.md) | What amino is for, the features it exists to build, the five requirements that purpose imposes, what it refuses to be, and how it compares to GraphQL. |
| [security.md](security.md) | Requirement 4 in full: the threat model, the six guarantees, what is not guaranteed, deployer responsibilities, and the current implementation status. |
| [architecture.md](architecture.md) | The pipeline from schema text to a target, the engine lifecycle, and the package layout. |

## Language reference

[`spec/SPEC.md`](../spec/SPEC.md) is the normative definition of the language. The guides below explain it with examples; where a guide and the spec disagree, the spec governs.

| Document | Covers |
|---|---|
| [../spec/SPEC.md](../spec/SPEC.md) | The specification: lexical rules, both languages, operator presets, typing, record validation, evaluation including missing values, SQL equivalence, error codes, and open issues. |
| [schema-language.md](schema-language.md) | Fields, primitives, lists, optional fields, constraints, structs, functions, custom types, export. |
| [expression-language.md](expression-language.md) | Atoms, operators and binding powers, presets, custom operators, what type checking does and does not do, what is deliberately absent. |
| [../spec/grammar/](../spec/grammar/) | The normative PEG grammars, checked against the [conformance corpus](../spec/conformance/README.md) by `just check-spec`. |

## Running expressions

| Document | Covers |
|---|---|
| [targets.md](targets.md) | The Python evaluator (compile, eval, match modes, decision validation), Postgres, ClickHouse, shared SQL behaviour, known divergences, and writing a target. |
| [../python/API.md](../python/API.md) | Every public function, class, and error in the Python host. |
| [../go/README.md](../go/README.md) | The Go host: API, how it differs from Python, and how to run its tests. |
| [../typescript/README.md](../typescript/README.md) | The npm package, on the Rust core compiled to WebAssembly: validating in the browser, and the evaluator for Node. |
| [../rust/README.md](../rust/README.md) | The Rust core, the reference implementation, with its Python and WebAssembly bindings. |
| [releasing.md](releasing.md) | What a release publishes, how to make one, and the one-time PyPI, npm, and GitHub setup. |

## Decision records

`adr/` holds the reasoning behind each major decision. Earlier ADRs are written in rules-engine vocabulary; ADR 005 reframes the project and notes how each earlier decision reads under the new framing.

| ADR | Title |
|---|---|
| [001](adr/001-engine-architecture-and-lifecycle.md) | Engine Architecture, Lifecycle, and Type Enforcement |
| [002](adr/002-dsl-interchange-format-and-multi-language.md) | DSL as Interchange Format and Multi-Language Strategy |
| [003](adr/003-extensibility-model.md) | Extensibility Model |
| [004](adr/004-schema-language-features.md) | Schema Language Features |
| [005](adr/005-one-language-for-user-written-conditions.md) | One Language for User-Written Conditions |
| [006](adr/006-repository-layout-for-multiple-hosts.md) | Repository Layout for Multiple Hosts |
| [007](adr/007-the-specification-is-normative.md) | The Specification Is Normative |
| [008](adr/008-the-rust-core-is-the-reference-implementation.md) | The Rust Core Is the Reference Implementation |
