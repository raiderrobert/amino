# Changelog

## Unreleased: the package runs on the Rust core, compiled to WebAssembly

The package now parses, type-checks, validates records, and evaluates with the Rust core in [`../rust/amino-core`](../rust/README.md), compiled to WebAssembly. `loadSchema()`, `Engine`, `Expression`, `CompiledRules`, `parseSchema()`, `Schema`, and `AminoError` keep their names and signatures, and the package follows [SPEC.md](../spec/SPEC.md), passing every corpus case that applies to it. The old pure-TypeScript version broke a number of the spec's rules, and fixing them changes what some code sees. This section lists every change an existing user can notice, with what to do about it.

### Installing and loading

- The package ships three WebAssembly modules in `wasm/`, and three entry points: `@raiderrobert/amino`, the default, which validates and evaluates and matches `pattern` constraints in linear time; `@raiderrobert/amino/validator`, which only validates and is the smallest; and `@raiderrobert/amino/browser`, which evaluates with the browser's `RegExp` and must not evaluate untrusted records on a server ([ADR 008](../docs/adr/008-the-rust-core-is-the-reference-implementation.md)). See the README for sizes.
- In Node each entry point loads its module synchronously, so `import` works as before. Elsewhere it loads the module with top-level `await` from `new URL("…_bg.wasm", import.meta.url)`, which Vite, webpack 5, esbuild, and browsers handle; a bundler has to copy the `.wasm` file as an asset.
- Node 20 or newer. Building the package from the repository needs the Rust toolchain pinned in `rust/justfile`; installing it from a packed tarball does not.
- An `Engine`, `CompiledRules`, or their records hold WebAssembly memory. The garbage collector frees it, but slowly; call the new `free()` to free it at once, for example when compiling rules per request. Callbacks that refer back to their engine do not keep it alive.

### Expressions are checked as the spec says

| Expression | Before | Now |
|---|---|---|
| `score > 1 = true`, `not` as a comparison operand | accepted | `syntax` |
| `lower (x)`, `a . b`, `['a' 'b']` | accepted | `syntax` |
| `1and`, `AND` | accepted, or `unknown_field` | `syntax` |
| `x is missing`, `x is not missing` | `syntax` | the presence test (SPEC.md §6.7) |
| `tags = ['a']` on a `List[Str]` field, and list operands checked only by their first element | accepted | `type_mismatch` |
| an expression whose result is a list or a struct | accepted | `type_mismatch` |
| an integer literal outside the 64-bit range, such as `9223372036854775808` | rounded to a JavaScript number | `syntax` |
| a control character or an unpaired surrogate in a string literal | accepted | `syntax` |
| past `maxLength` | `syntax` | `length_exceeded` |

`maxLength` now counts octets of UTF-8, not UTF-16 code units, and `maxDepth` counts nesting as SPEC.md §6.6 defines it, so `(((a > 1)))` is depth 3 and passes `maxDepth: 3`, where it failed before. `maxDepth` can be at most 250 in these builds.

Every `AminoError` now has `offset`, where in the text the error is, counted in Unicode scalar values, and `detail`, the message without the code in front. `message` keeps its `code: …` form.

### Missing values are unknown

A comparison with a missing field used to fail, and `and` and `or` turned the failure into false, so wrapping it in `not` could make a rule match: `not (score > 5 or active)` matched a record with no `score` and `active` false. Now the comparison is unknown, `not` of unknown is unknown, and unknown never matches ([SPEC.md §9.3](../spec/SPEC.md#93-logical-operators)). Use `score is missing` to ask about the field.

A function is no longer called when a required argument is missing; the call is unknown. It gets one argument per declared parameter, with `null` for an optional parameter whose argument is missing or omitted, so a default value in the JavaScript signature no longer applies.

### Evaluation errors are reported

A function or custom operator that throws still makes the rule not match. The new `CompiledRules.outcomes()` reports it as `{ kind: "error", code: "evaluation", message }`, beside values and `{ kind: "unknown" }`.

### Match modes

- A rule matches only when its value is `true`. In `all`, `first`, and `inverse` mode a rule must be `Bool`, or `compile()` throws `type_mismatch`; before, a number or string matched when it was truthy.
- In `score` mode an `Int` or `Float` rule still adds its value, and a true `Bool` rule adds 1. With `threshold`, `matched` now lists only the rules whose value was `true`.

### Record validation

- The error code is `record_validation`, as in SPEC.md §11, instead of `decision_validation`. `AminoError.field` is still the first failing field path.
- Struct fields, constraints, and custom type validators are all checked. A string with an unpaired surrogate does not conform.
- Numbers keep their exact values: an integer outside JavaScript's safe range, such as `2 ** 60`, a `bigint`, and a value from `JSON.rawJSON` reach the core as the exact integer. A `bigint` used to be rejected. `Infinity` does not conform to `Float`.
- Strings compare by code point, as SPEC.md §9.4 says, not by UTF-16 code unit, so text outside the Basic Multilingual Plane orders differently.
- Keys the schema does not declare are ignored, whatever their values, including values with no JSON form such as a cycle.
- `MatchResult.warnings` is still a list of strings, with new wording: one warning per field path loose mode made missing, such as `Field 'score' is missing or does not conform to the schema, so it is treated as missing`. The new `MatchResult.diagnostics` gives the same warnings as `{ code: "record_validation", field, message }`.

### Options

- `customOperators[].inputTypes` must name types as schema text writes them, such as `["Int", "Int"]` or `["ipv4", "cidr"]`. Leaving it out, or using `"*"`, throws `config`; the type check picks among the definitions of a token by operand type (SPEC.md §7.5).
- Associativity is respected, and `"none"` is accepted. Without `associativity`, an infix operator takes the associativity of the operators already at its binding power, so an operator at 40 is non-associative like the comparisons and `a near b near c` is a syntax error; before, every operator was left-associative unless it said otherwise.
- A registration SPEC.md §6.5 forbids throws `operator_conflict`, for example a built-in token such as `=` with another binding power. Registering `=` at binding power 40 with named input types is now an overload rather than a conflict.
- `types` can no longer replace a built-in custom type such as `email`; that throws `config`. Use a new name.
- An unknown token in an `operators` list, such as `["=", "bogus"]`, throws `config`; it was ignored before.
- `functions` entries the schema does not declare are ignored, as before.

### The schema and the expression tree

- `exportSchema()` and `Schema.export()` write constraints in the order the schema wrote them, and put spaces inside struct braces: `struct A { b: Str }` and `x: Int {min: 0, max: 5}`, where the old text was `struct A {b: Str}` and `x: Int {max: 5, min: 0}`. Both denote the same schema.
- `Schema.validate()` is gone; `loadSchema()` validates. `FunctionDef` gains `returnOptional`.
- A list literal's `type` is its static type, such as `List[Str|Str]` for `['a', 'b']`, not `List`.
- A literal integer outside the safe range is a `bigint`, not a rounded number.
- `def.fn` on a `Unary` or `Binary` node is `undefined` for a built-in operator, which had a JavaScript implementation before. The new `def.custom` says which kind it is, and `def.associativity` can be `"none"`.
- `Presence` is a new node type.

### Added

`CompiledRules.outcomes()`, `CompiledRules.free()`, `Engine.free()`, `Outcome`, `Diagnostic`, `MatchResult.diagnostics`, `Presence`, `languageVersion()`, `AminoError.offset` and `AminoError.detail`, the `validator` and `browser` entry points, and the `length_exceeded` and `record_validation` codes.
