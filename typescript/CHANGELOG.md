# Changelog

## 0.2.0: the package runs on the Rust core, compiled to WebAssembly

The package now parses, type-checks, validates records, and evaluates with the Rust core in [`../rust/amino-core`](../rust/README.md), compiled to WebAssembly. `loadSchema()`, `Engine`, `Expression`, `CompiledRules`, `parseSchema()`, `Schema`, and `AminoError` keep their names and signatures, and the package follows [SPEC.md](../spec/SPEC.md), passing every corpus case that applies to it. The old pure-TypeScript version broke a number of the spec's rules, and fixing them changes what some code sees. This section lists every change an existing user can notice, with what to do about it.

### Installing and loading

- The package ships three WebAssembly modules in `wasm/`, and three entry points: `@raiderrobert/amino`, the default, which validates and evaluates and matches `pattern` constraints in linear time; `@raiderrobert/amino/validator`, which only validates and is the smallest; and `@raiderrobert/amino/browser`, which evaluates with the browser's `RegExp` and must not evaluate untrusted records on a server ([ADR 008](../docs/adr/008-the-rust-core-is-the-reference-implementation.md)). See the README for sizes.
- In Node each entry point loads its module synchronously, so `import` works as before. Elsewhere it loads the module with top-level `await` from `new URL("amino_<build>_bg.wasm", import.meta.url)`. The README says what Vite and esbuild need; other bundlers need top-level `await` and each `.wasm` file where its URL points.
- Node 20 or newer. The package is on npm as `@raiderrobert/amino`. `pnpm add github:…#path:typescript` no longer works, because the WebAssembly modules are built, not committed: to try unreleased changes, build the package from a full checkout with the Rust toolchain pinned in `rust/justfile`, pack it, and install the tarball. `pnpm pack` refuses to pack an unbuilt package.
- The package is larger: the pure-TypeScript package was 7.5 KB gzipped, and the entry points are now 228.5 KB for the default, 102.6 KB for `browser`, and 44.2 KB for `validator`, gzipped, WebAssembly and JavaScript together.
- An `Engine`, `CompiledRules`, or their records hold WebAssembly memory. The garbage collector frees it, but slowly; call the new `free()` to free it at once, for example when compiling rules per request. Freeing twice does nothing, and an engine or rule set used after it is freed, or rules whose engine is freed, throw `config`; that holds for a rule set with no rules too. Callbacks that refer back to their engine do not keep it alive.

### Speed

Measured with `rust/bench/bench_ts.mjs` on Node 26 on an Apple M-series Mac, against the pure-TypeScript package, with each evaluation warmed before it is timed ([#37](https://github.com/raiderrobert/amino/pull/37)). The corpus row uses the 68 eval corpus expressions both versions compile. `rust/bench/results/ts.json` has the numbers.

| Workload | Pure TypeScript | Now |
|---|---|---|
| Checking each keystroke of the corpus expressions, mean | 7.6 µs | 3.2 µs |
| One rule over 1,200 records, with the full `MatchResult` | 0.75 ms | 0.72 ms |
| The same with the `browser` entry point | 0.75 ms | 1.01 ms |
| Each eval corpus expression against each of its records | 1.31 µs | 0.62 µs |
| 1, 10, and 30 rules over 1,200 records of two fields | 0.30, 0.96, and 2.02 ms | 0.28, 0.83, and 1.89 ms |

Records reach the WebAssembly module in a compact binary form, written once per call, so a large batch costs about what it did before and a small one less. The `browser` entry point is compiled for size, which makes it slower on large batches.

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

`maxLength` now counts octets of UTF-8, not UTF-16 code units, and `maxDepth` counts nesting as SPEC.md §6.6 defines it, so `(((a > 1)))` is depth 3 and passes `maxDepth: 3`, where it failed before. Both must be positive integers; `maxDepth` can be at most 250 in these builds and `maxLength` at most 1,000,000, and anything else throws `config`. Each distinct binding power of an engine's operators adds a precedence level, and each level adds to the stack a nested expression needs. These builds support 19 distinct binding powers, 15 beyond the 4 built-in ones, and refuse a larger operator set with `config`, as SPEC.md §6.6 allows; every operator set they accept supports the default depth of 100. A `maxDepth` above what an engine's binding powers fit is refused with `config` too: the standard operators fit 250.

Every `AminoError` now has `offset`, where in the text the error is, counted in Unicode scalar values, and `detail`, the message without the code in front. `message` keeps its `code: …` form.

### Missing values are unknown

A comparison with a missing field used to fail, and `and` and `or` turned the failure into false, so wrapping it in `not` could make a rule match: `not (score > 5 or active)` matched a record with no `score` and `active` false. Now the comparison is unknown, `not` of unknown is unknown, and unknown never matches ([SPEC.md §9.3](../spec/SPEC.md#93-logical-operators)). Use `score is missing` to ask about the field.

A function is no longer called when a required argument is missing; the call is unknown. It gets one argument per declared parameter, with `null` for an optional parameter whose argument is missing or omitted, so a default value in the JavaScript signature no longer applies.

### Evaluation errors are reported

A function or custom operator that throws still makes the rule not match. The new `CompiledRules.outcomes()` reports it as `{ kind: "error", code: "evaluation", message }`, beside values and `{ kind: "unknown" }`. Whatever a callback throws, even a value that cannot be turned into text, is reported this way, and the engine keeps working.

### Match modes

- A rule matches only when its value is `true`. In `all`, `first`, and `inverse` mode a rule must be `Bool`, or `compile()` throws `type_mismatch`; before, a number or string matched when it was truthy.
- In `score` mode an `Int` or `Float` rule still adds its value, and a true `Bool` rule adds 1. With `threshold`, `matched` now lists only the rules whose value was `true`.

### Record validation

- The error code is `record_validation`, as in SPEC.md §11, instead of `decision_validation`. `AminoError.field` is still the first failing field path.
- Struct fields, constraints, and custom type validators are all checked. A string with an unpaired surrogate does not conform.
- Numbers keep their exact values: an integer outside JavaScript's safe range, such as `2 ** 60`, a `bigint`, and a value from `JSON.rawJSON` reach the core as the exact integer. A `bigint` used to be rejected. `Infinity` does not conform to `Float`.
- Strings compare by code point, as SPEC.md §9.4 says, not by UTF-16 code unit, so text outside the Basic Multilingual Plane orders differently.
- Keys the schema does not declare are ignored, whatever their values, including values with no JSON form such as a cycle.
- Records are read the same way on every Node version: each object's own enumerable properties, never its `toJSON` method, so a `Date` in a `Str` field does not conform. `undefined` makes a field missing; a function or a symbol in a declared field is present and does not conform. Every array position is read, and a hole is `null`.
- `MatchResult.warnings` is still a list of strings, with new wording: one warning per field path loose mode made missing, such as `Field 'score' is missing or does not conform to the schema, so it is treated as missing`. The new `MatchResult.diagnostics` gives the same warnings as `{ code: "record_validation", field, message }`.

### Options

- `customOperators[].inputTypes` must name types as schema text writes them, such as `["Int", "Int"]` or `["ipv4", "cidr"]`. Leaving it out, or using `"*"`, throws `config`; the type check picks among the definitions of a token by operand type (SPEC.md §7.5). A `kind` other than `infix` or `prefix` throws `operator_conflict`, as SPEC.md §6.5 requires, and an `associativity` other than `left`, `right`, or `none` throws `config`. A tab in an input or result type is whitespace, as in schema text.
- Associativity is respected, and `"none"` is accepted. Without `associativity`, an infix operator takes the associativity of the operators already at its binding power, so an operator at 40 is non-associative like the comparisons and `a near b near c` is a syntax error; before, every operator was left-associative unless it said otherwise.
- A registration SPEC.md §6.5 forbids throws `operator_conflict`, for example a built-in token such as `=` with another binding power. Registering `=` at binding power 40 with named input types is now an overload rather than a conflict.
- `types` can no longer replace a built-in custom type such as `email`; that throws `config`. Use a new name.
- An unknown token in an `operators` list, such as `["=", "bogus"]` or `["standard"]`, throws `config`; it was ignored before. An empty list enables only `and`, `or`, and `not`.
- `functions` entries the schema does not declare are ignored, as before.

### The schema and the expression tree

- `exportSchema()` and `Schema.export()` write constraints in the order the schema wrote them, and put spaces inside struct braces: `struct A { b: Str }` and `x: Int {min: 0, max: 5}`, where the old text was `struct A {b: Str}` and `x: Int {max: 5, min: 0}`. Both denote the same schema.
- `Schema.export()` writes text that reads back as the same schema. A constraint value the parser read is written as it was read, so a float stays a float after other values in its list change. A new number is written as a float in a `Float` field and exactly elsewhere, so `2 ** 60` is `1152921504606846976`, not `1152921504606847000`. A number outside the `Int` range, such as `2n ** 70n`, is written as an exact float where a float literal is allowed: in a bound such as `min`, and in `oneOf` or `const` of a `Float` field or of a custom type whose base type is not known. A length or item count, such as `maxLength` or `minItems`, is always written as an integer. Where no literal can hold a number, such as a fraction or a negative number in a length, a fraction in an `Int` field's `oneOf`, or a `bigint` no float holds exactly, `export()` throws `schema_validation`. Anything schema text cannot say, such as a string with a quote or a line break, a name with a space or a reserved word such as `AND`, a type that does not parse such as `List[Int|]`, or `NaN`, throws `schema_validation` instead of being written as text that means something else or does not parse. Constraints added after parsing come after the written ones, by key, as the Go package writes them.
- `Engine.exportSchema()` writes the schema the engine was built with. Editing `engine.schema` used to change both the export and what the engine checked; the engine cannot change now, so the export no longer follows the edits either.
- `FunctionDef` gains `returnOptional`, and `MatchResult` gains `diagnostics`; both are optional in the types, so existing literals still type-check. `new Schema()`, `Schema.validate(customTypes)`, and `new Expression(root, schema, types)` work as before, and `export()` writes what the schema's arrays hold, including constraint lists changed in place. `new CompiledRules(engine, rules, config)` still takes rules written as functions, `{ id, fn, meta }`: `fn` gets the record as the core validated it and the engine's functions, and its value is read like an expression's, so it matches only when it is `true`. The record's declared fields are copies, read once and frozen, so a getter cannot hand `fn` a value validation never saw and one rule cannot change what the next one sees; loose mode leaves out the fields it made missing, and undeclared fields are passed as they are. Every field is an own property of the record, including one named `__proto__`. `Schema.validate()` checks names, references, and cycles, as it did; `loadSchema()` checks the rest of SPEC.md §5.8.
- A `schema_validation` error from `loadSchema()` no longer names the field: `AminoError.field` is `undefined`, and the message names only the problem, such as `unknown type Unknown`. `Schema.validate()` and strict record validation still set `field`.
- Schema text with an unpaired surrogate throws `schema_parse`, as SPEC.md §4.1 says.
- `Schema.lookup()` follows a dotted path one field at a time instead of indexing every path when the schema is built, and `Schema.validate()` checks each struct once. Both take time linear in the schema; before, a schema whose structs share nested structs could take time exponential in its depth. A type named like a property of every object, such as `toString`, has `kind` `Custom`.
- A list literal's `type` is its static type, such as `List[Str|Str]` for `['a', 'b']`, not `List`.
- A literal integer outside the safe range is a `bigint`, not a rounded number.
- `def.fn` on a `Unary` or `Binary` node is `undefined` for a built-in operator, which had a JavaScript implementation before. The new `def.custom` says which kind it is, and `def.associativity` can be `"none"`.
- `Presence` is a new node type.

### Added

`CompiledRules.outcomes()`, `CompiledRules.free()`, `Engine.free()`, `Outcome`, `Diagnostic`, `MatchResult.diagnostics`, `Presence`, `languageVersion()`, `AminoError.offset` and `AminoError.detail`, the `validator` and `browser` entry points, and the `length_exceeded` and `record_validation` codes.
