# Changelog

## 0.2.0: the package runs on the Rust core

The package now parses, type-checks, validates records, and evaluates with the Rust core in [`../rust/amino-core`](../rust/README.md), compiled to WebAssembly by [`../rust/amino-ffi`](../rust/README.md) and run with wazero, with no cgo. `LoadSchema`, the options, `Engine`, `Expression`, `CompiledRules`, `ParseSchema`, `Schema`, the tree's node types, and `Error` keep their names, and the package follows [SPEC.md](../spec/SPEC.md), passing every corpus case. The old pure Go version broke a number of the spec's rules, and fixing them changes what some code sees. This section lists every change an existing user can notice, with what to do about it. One signature changes: `Schema.Export` now returns an error too.

### Installing

- Go 1.25 or newer, up from 1.22, which wazero needs. The module now depends on `github.com/tetratelabs/wazero`.
- The core is embedded as a 643 KB WebAssembly module, and wazero's compiler comes with it, so a program that evaluates one rule grew from 2.4 MB to 5.8 MB stripped.
- The first engine in a process compiles the module, which took 185 to 206 ms on an Apple M2 Pro; later engines take about 22 µs, which includes reading the schema's declarations and export text so that `Schema()` and `ExportSchema()` need nothing more from the core. On platforms where wazero has no compiler, anything other than amd64 and arm64, it interprets the module, which is much slower.
- Each evaluation runs in an instance of the module, with its own memory, starting at 1.2 MB. Goroutines evaluating at the same time use different instances, and the package keeps up to `GOMAXPROCS` of them idle, or 4 if that is more. An instance's memory grows to fit the largest batch it has evaluated and does not shrink. An engine or rule set that is garbage collected is freed in the instances that hold a copy of it: at once in idle ones, and on release in busy ones.

### Expressions are checked as the spec says

| Expression | Before | Now |
|---|---|---|
| `score > 1 = true`, `not` as a comparison operand, a prefix operator in any operand position | accepted | `syntax` |
| `lower (x)`, `a . b`, `['a' 'b']`, `1and` | accepted | `syntax` |
| `AND`, a reserved word as an operand | `unknown_field` | `syntax` |
| `not internal`, and `_(x)` beside a prefix operator `_` | misread as `not in` followed by `ternal`, and as the operator `_` | `not` applied to the field `internal`, and a call of the function `_` |
| `x is missing`, `x is not missing` | `syntax` | the presence test (SPEC.md §6.7) |
| `tags = ['a']` on a `List[Str]` field, and list operands checked only by their first element | accepted | `type_mismatch` |
| an expression whose result is a list or a struct | accepted | `type_mismatch` |
| a control character or invalid UTF-8 in a string literal | accepted | `syntax` |
| past `WithMaxLength` | `syntax` | `length_exceeded` |
| `-0.0` | negative zero | positive zero, the one `Float` zero (SPEC.md §8.2) |

Errors are reported in the order of SPEC.md §7.7, so a syntax error later in the text wins over an unknown field before it, and the length and depth limits come before a bad character.

`WithMaxDepth` counts nesting as SPEC.md §6.6 defines it, not parser recursion, so `(((a > 1)))` is depth 3 and passes `WithMaxDepth(3)`, and 100 levels of parentheses pass the default. The maximum depth can be at most 250 and the maximum length at most 1,000,000; more, or a negative value, is a `config` error. Zero still means the default. Each distinct binding power of an engine's operators adds a precedence level, and each level adds to the stack a nested expression needs. The module supports 19 distinct binding powers, 15 beyond the 4 built-in ones, and refuses a larger operator set with `config`, as SPEC.md §6.6 allows; every operator set it accepts supports the default depth of 100, and a maximum depth above what an engine's binding powers fit is refused with `config`: the standard operators fit 250. Where wazero interprets the module, because its compiler cannot run on the platform or cannot map executable memory, the interpreter's fixed number of call frames lowers that to 8 distinct binding powers, the least SPEC.md allows, and a maximum depth of 191 for the standard operators.

### Missing values are unknown

A comparison with a missing field used to fail, and `and` and `or` turned the failure into false, so wrapping it in `not` could make a rule match: `not (score > 5 or active)` matched a record with no `score` and `active` false. Now the comparison is unknown, `not` of unknown is unknown, and unknown never matches ([SPEC.md §9.3](../spec/SPEC.md#93-logical-operators)). Use `score is missing` to ask about the field. `x not in []` is true even when `x` is missing (SPEC.md §9.4).

A function is no longer called when a required argument is missing; the call is unknown. It gets one argument per declared parameter, with `nil` for an optional parameter whose argument is missing, so `is_null(score)` now sees `nil` for a record without `score`.

### Evaluation errors are reported

A function or custom operator that returns an error still makes the rule not match. The new `CompiledRules.Outcomes` reports it as an `Outcome` with `Kind` `OutcomeError` and its message, beside values and `OutcomeUnknown`.

A callback that panics still panics in the goroutine that called `Eval`, `EvalOne`, or `Outcomes`, but only once the core has finished the batch: the calls after it fail without running any callback.

### Match modes

- A rule matches only when its value is `true`. In `all`, `first`, and `inverse` mode a rule must be `Bool`, or `Compile` returns `type_mismatch`; before, a number or string matched when it was truthy.
- In `score` mode an `Int` or `Float` rule still adds its value, and a true `Bool` rule adds 1. With `Threshold`, `Matched` now lists only the rules whose value was `true`.
- An unknown `Mode` is a `config` error from `Compile`, not from evaluation.

### Records

- The error code is `record_validation`, as in SPEC.md §11. `CodeDecisionValidation` is now a deprecated name for `CodeRecordValidation`, so code that compares against the constant keeps working, but its text is `record_validation`, not `decision_validation`. `Error.Field` is still the first failing field path, now a dotted path into a struct when that is where the problem is. As before, `Eval`, and the new `Outcomes`, stop at the first record strict mode rejects: callbacks run for the records before it and for its own validation, and not for any record after it.
- Struct fields, constraints, and custom type validators are all checked; struct fields were not.
- Numbers keep their exact values: an `int64` past 2^53 compares exactly, a `uint64` past the `Int` range does not conform to `Int`, and a `json.Number` is the decimal number it holds. An infinite float or NaN does not conform to `Float`, and a negative zero becomes positive zero.
- A string that is not valid UTF-8 does not conform. It was accepted.
- Any Go integer or float type is a number, any slice or array is an array, and any map with string keys is an object, so `[]string` conforms to `List[Str]` and `map[string]int` to a struct. Before, a list had to be `[]any` and a struct `map[string]any`. A value with no JSON form, such as a Go struct or a function, is present and does not conform.
- `MatchResult.Warnings` is still a list of strings, with new wording: one warning per field path loose mode made missing, such as `Field 'score' is missing or does not conform to the schema, so it is treated as missing`. The new `MatchResult.Diagnostics` gives the same warnings with their code and field path.
- Functions, custom operators, and validators receive values of their declared types: `int64`, `float64`, `string`, `bool`, `[]any`, or `map[string]any` for a struct, with every declared field and `nil` for a missing one. Before, they received whatever Go value the record held, such as an `int`. A function's result is read as a value of its declared result type: an `int` result of a `Float` function becomes a `float64`, a result of another type is an evaluation error, and `nil` is a missing value.

### Options

- `WithOperator` needs `InputTypes`, named as schema text writes them, such as `[]string{"Int", "Int"}` or `[]string{"ipv4", "cidr"}`. Leaving it out, or using `"*"`, is a `config` error; the type check picks among the definitions of a token by operand type (SPEC.md §7.5). `ReturnType` defaults to `"Bool"`. A `Kind` other than `infix` or `prefix` is an `operator_conflict` error, as SPEC.md §6.5 requires; an `Associativity` other than `left`, `right`, or `none`, on an infix or a prefix operator, is a `config` error, and so is a binding power that is not positive.
- Associativity is respected, and `"none"` is accepted. Without `Associativity`, an infix operator takes the associativity of the operators already at its binding power, so an operator at 40 is non-associative like the comparisons and `a near b near c` is a syntax error; before, every operator was left-associative unless it said otherwise.
- A registration SPEC.md §6.5 forbids is an `operator_conflict` error, for example a built-in token such as `=` with another binding power. Registering `=` at binding power 40 with named input types is now an overload.
- `WithType` can no longer replace a built-in custom type such as `email`, or register a name twice; that is a `config` error. Use a new name.
- An unknown name in `WithOperatorList`, such as `"bogus"` or `"standard"`, is a `config` error; it was ignored.
- `WithFunction` for a function the schema does not declare is still ignored.

### The schema

- Schema text is checked as SPEC.md §5 says. These used to be accepted and are now errors: several declarations on one line, constraints without commas, a reserved word such as `in` or `AND` as a name, a struct named like a primitive or a reserved type name such as `Date`, a struct that contains a list of itself, an unknown constraint key or one for another base type, a float in `oneOf` for an `Int` field, a required parameter after an optional one, and a `pattern` that is not an I-Regexp or breaks the limits of SPEC.md §5.11. These used to be errors and are now accepted: `List[Int | Str]` with spaces, list types inside lists, optional list elements, and a function returning a list.
- `Engine.Schema()` returns the schema's declarations, read when the engine is built. Changing them changes neither the engine nor `ExportSchema()`; before, the engine read them.
- `ExportSchema()` writes constraints in the order the schema wrote them, puts spaces inside struct braces, and marks an optional function result with `?`: `struct A { b: Str }` and `x: Int {min: 0, max: 5}`, where the old text was `struct A {b: Str}` and `x: Int {max: 5, min: 0}`. Both denote the same schema.
- `Schema.Export()` returns `(string, error)`. It writes what the slices hold, in the same format, and returns `schema_validation` for anything schema text cannot say, such as a name that is not a name or is a reserved word, a type that does not parse, a string with a quote or a line break, NaN, or a number no literal can hold where it is, instead of writing text that means something else or does not parse. It parses what it writes to make sure. A `float64` is written as a float literal where one can stand and an integer as an integer literal; an integer outside the `Int` range is written as an exact float where a float can stand. Change `s := schema.Export()` to `s, err := schema.Export()`.
- `Function` gains `ReturnOptional`.
- `Schema.Lookup` follows a dotted path one field at a time, reading the slices at each step, so its time grows with the path and the size of the schema. Building a schema used to index every path, which took time exponential in the depth of a schema whose structs share nested structs.
- `ParseSchema` checks only the grammar, as before; `LoadSchema` checks the rest of SPEC.md §5.8.

### The expression tree

- A list literal's `Type` is its static type, such as `List[Str|Str]` for `['a', 'b']`, not `List`.
- `Def` on a `Unary` or `Binary` node describes the built-in operator with `Fn` nil, where the comparisons had a Go implementation before. The new `Def.Custom` says which kind it is, and `Def.Associativity` can be `"none"`.
- `Presence` is a new node type. A target that walks the tree should handle it or refuse it.

### Errors

- `Error` gains `Offset`, the byte offset into the schema or expression text the error is about, or -1.
- An error that is not an `*Error` means the WebAssembly core failed, which is a bug in amino; it wraps the new `ErrCoreFailed`.

### SQL targets

- An expression whose type is not `Bool` cannot be a predicate, so `Compile` returns `unsupported` for it.
- The presence test renders as `IS NULL` or `IS NOT NULL`.
- A field of struct or list type needs a column mapping, as a nested field already did; without one, `Compile` returns `unsupported`.
- A custom operator is refused even when it overloads a built-in token, such as `=` with named input types.
- Long `and` and `or` chains render without recursing down them.
- A call to any declared function is still emitted by name instead of refused when it is not configured for SQL, as Python's targets do; the corpus records it as an expected failure.

### Speed

Measured with `../rust/bench/go/bench.sh` on an Apple M2 Pro with Go 1.27, against the pure Go version. Results are in `../rust/bench/results/go.json`.

| Workload | Pure Go | Now |
|---|---|---|
| Checking each keystroke of the corpus expressions, mean | 4.0 µs | 0.9 µs |
| The same, 99th percentile | 41.0 µs | 3.7 µs |
| Parsing a whole corpus expression | 2.9 µs | 1.8 µs |
| 100 levels of parentheses | 46 µs | 23 µs |
| A 10,000-byte expression | 6.4 µs | 13.8 µs |
| Building an engine | 8.5 µs | 22.1 µs, after the first engine's 185 ms |
| One rule against one record | 0.8 µs | 2.2 µs |
| One rule against 1,200 records | 0.9 ms | 2.2 ms |
| The same on 12 goroutines at once: wall time divided by 12, a measure of throughput, not of the latency one caller sees | 0.27 ms | 0.33 ms |

Evaluation is slower because each record is copied into the module and validated there, against the whole schema, before any rule runs.

### Known limits

- Every process pays the first engine's compile, about 200 ms, again. Long-running services pay it once, but command-line tools and other short-lived processes pay it on every run. wazero can keep the compiled module on disk for later processes; [#35](https://github.com/raiderrobert/amino/issues/35) tracks using that.
- Wherever wazero interprets the module, the package is much slower, and it supports at most 8 distinct operator binding powers and a maximum depth of 191 for the standard operators. wazero interprets it on platforms where it has no compiler, anything but amd64 and arm64, and on amd64 and arm64 too when the compiler cannot run, such as where the process may not map executable memory.

### Struct literals

`Error` gains `Offset`, `Function` gains `ReturnOptional`, `OperatorDef` gains `Custom`, `MatchResult` gains `Diagnostics`, and `Field` gains an unexported field. A literal of one of these types that lists its values by position, such as `amino.Error{amino.CodeConfig, "message", ""}`, no longer compiles; a `Field` literal by position cannot be written at all. Name the fields, as in `amino.Error{Code: amino.CodeConfig, Message: "message"}`, which compiles before and after.

### Added

`Engine.Validate`, `CompiledRules.Outcomes`, `Outcome`, `OutcomeKind`, `Presence`, `Diagnostic`, `MatchResult.Diagnostics`, `Error.Offset`, `ErrCoreFailed`, `CodeLengthExceeded`, `CodeRecordValidation`, `Function.ReturnOptional`, and `OperatorDef.Custom`.
