# Changelog

## 0.2.0: the package runs on the Rust core

The package now parses, type-checks, validates records, and evaluates with the Rust core in [`../rust/amino-core`](../rust/README.md), through a compiled extension. The public API keeps its names and signatures, and the package follows [SPEC.md](../spec/SPEC.md) exactly, passing every corpus case that applies to it. The old pure-Python version broke a number of the spec's rules, and fixing them changes what some code sees. This section lists every change an existing user can notice, with what to do about it.

### Installing

The package is on PyPI as `amino-lang`, since `amino` there is another project; `import amino` is unchanged. Wheels cover Python 3.10 and later on Linux on x86_64 and aarch64 (glibc 2.28 or newer), macOS on x86_64 and arm64, and Windows on x86_64 and arm64. Anywhere else, and when installing from Git, pip builds the extension, which needs a Rust toolchain, 1.88 or newer. The database extras are now `amino-lang[postgres]` and `amino-lang[clickhouse]`.

### Expressions are checked when they are parsed

`parse()`, `compile()`, and `eval()` now reject an expression that the spec rejects, instead of evaluating it to false.

| Expression | Before | Now |
|---|---|---|
| `name = 5` on a `Str` field, `score contains 'x'` on an `Int` field | parsed, never matched | `TypeMismatchError` |
| `'a' in tags` on a `List[Str]` field | matched when the list held `'a'` | `TypeMismatchError`: `in` needs a list literal on the right |
| `g(score) = 1` with no `g` in the schema | parsed, never matched | `RuleParseError` with code `unknown_function` |
| `score` as a rule, on an `Int` field | matched when the value was truthy | `TypeMismatchError` from `compile()`, except in `score` mode |
| `score > 1 = true`, `not` as a comparison operand, `['a' 'b']` | accepted | `RuleParseError` with code `syntax` |
| an empty or truncated expression | `IndexError` | `RuleParseError` with code `syntax` |
| over 10,000 octets or 100 levels of nesting | accepted, or `RecursionError` | `RuleParseError` with code `length_exceeded` or `depth_exceeded` |

`TypeMismatchError` is now a subclass of `RuleParseError`, so `except RuleParseError` still catches every rejected expression. Every error from the core carries `code`, the error code of SPEC.md §11, and `offset`, where in the text the problem is; check `code` rather than the message, which has changed.

### Missing values are unknown

A comparison with a missing field used to fail, and `and` and `or` turned the failure into false. So wrapping it in `not` could make a rule match: `not (score > 5 or active)` matched a record with no `score` and `active` false. Now the comparison is unknown, `not` of unknown is unknown, and unknown never matches ([SPEC.md §9.3](../spec/SPEC.md#93-logical-operators)). `false and unknown` is still false and `true or unknown` is still true.

To ask about the field itself, use the new presence test: `score is missing`, `score is not missing`.

A function is no longer called when a required argument is missing; the call is unknown. It now gets one argument per declared parameter, with `None` for an optional parameter whose argument is missing or omitted, so a default value in the Python signature no longer applies.

### Evaluation errors are reported

An exception in a function or custom operator still makes the rule not match. It is now an error outcome, which the new `CompiledRules.outcomes()` reports with the code `evaluation` and the exception's message. `KeyboardInterrupt`, `SystemExit`, and other exceptions that are not an `Exception` propagate out of `eval()` and `outcomes()`, as they did before.

### Match modes

- A rule matches only when its value is `True`. In `all`, `first`, and `inverse` mode a rule must be `Bool`, or `compile()` raises `TypeMismatchError`.
- In `score` mode an `Int` or `Float` rule still adds its value, and a true `Bool` rule adds 1. With `threshold`, `matched` now lists only the rules whose value was `True`; a numeric rule no longer appears there because its value was nonzero.

### Decision validation

Decisions are now validated as [SPEC.md §8](../spec/SPEC.md#8-records) says:

- Struct fields, constraints, and custom type validators are checked, including the built-in `ipv4`, `ipv6`, `cidr`, `email`, and `uuid` validators, which did not run before.
- A number with no fractional part, such as `5.0`, is an `Int`; it was rejected before. `True` is never an `Int` or `Float`. Integers outside the 64-bit range and infinite floats do not conform.
- Keys the schema does not declare are ignored, whatever their values, as before.
- A declared field whose value has no JSON form, such as a `UUID` object, does not conform.
- In loose mode a field that does not conform is made missing, so rules see it as missing rather than as false. `MatchResult.warnings` is still a list of strings, but the wording has changed: one warning per field path, such as `Field 'score' is missing or does not conform to the schema, so it is treated as missing`. The new `MatchResult.diagnostics` has the same warnings as `Diagnostic(code, field, message)`, with the code `record_validation` and the path in `field`.
- In strict mode `DecisionValidationError` has the code `record_validation`, the first failing path in `field` as before, and a new message naming every failing path.
- `decisions_mode` is checked by `load_schema()`; an invalid value raised `ValueError` from `compile()` before.

### Registering custom types

- `register_type()` no longer replaces a type. A name that is already a custom type, including a built-in such as `email` or `ipv4`, raises `SchemaValidationError` ([SPEC.md §5.7](../spec/SPEC.md#57-custom-types)). Register a new name and use it in the schema. These errors, and an unknown base type, have the code `config`, as the npm and Go packages report them.
- A schema may now name a type that is registered after `load_schema()`. A schema that refers to an unregistered type, such as `ip: newtype`, used to raise `SchemaValidationError` at once; now the schema is validated when registration closes. Errors no registration could fix, such as a duplicate name, are still raised by `load_schema()`. With more than four unregistered type names, only a duplicate name is raised then, and everything else waits for registration to close.

### Registering custom operators

- `input_types` and `return_type` must name types as schema text writes them: `("Int", "Int")`, `("ipv4", "cidr")`, `("List[Str]",)`. The default `("*", "*")` and any other `*` raise `ConfigError`, which is a `ValueError` too; the type check picks among overloads by operand type ([SPEC.md §7.5](../spec/SPEC.md#75-overloads-and-custom-operators)).
- `kind="postfix"`, which was accepted and parsed as infix, raises `OperatorConflictError`, as SPEC.md §6.5 requires of a fixity other than infix or prefix. An unknown `associativity` raises `ConfigError`, as do a definition with both or neither of `symbol` and `keyword`, and a binding power that is not a positive integer. These raised a plain `ValueError` before, or an `OverflowError` for a negative binding power.
- Associativity is respected. Before, every operator was left-associative. Without `associativity`, an infix operator now takes the associativity of the operators already at its binding power, so an operator at 40 is non-associative like the comparisons, and `a near b near c` is a syntax error.
- A registration [SPEC.md §6.5](../spec/SPEC.md#65-custom-operators-and-derived-grammars) forbids raises `OperatorConflictError`: for example, `associativity="left"` at binding power 40, or a built-in token such as `=` with another binding power.
- Prefix operators are type-checked like infix ones.

### Closing registration

Registration now closes at the first `parse()`, `compile()`, `eval()`, or `export_schema()`, or at the new `freeze()`. `export_schema()` did not close it before, so code that exported and then registered must register first. `Expression.schema.export_schema()` returns the same text.

### Operator presets

An unknown preset name, and an unknown token in a preset list, raise `ConfigError`. It is a subclass of both `AminoError` and `ValueError`, so `except ValueError` still works for the unknown name. An unknown token in a list, such as `["=", "bogus"]`, used to be ignored ([SPEC.md §6.4](../spec/SPEC.md#64-presets)).

### The expression tree

- A list literal's `type_name` is its static type, such as `List[Str|Str]` for `['a', 'b']`, not `List`.
- `fn` on `BinaryOp` and `UnaryOp` is the implementation of the custom operator the type check selected, and `None` for a built-in operator, which had a Python lambda before.
- `PresenceTest` is a new node type. A target that walks the tree should handle it or raise `UnsupportedExpressionError`.
- `Expression.schema.get_field()` follows a dotted path one field at a time instead of looking it up in an index of every path. The first `Engine.parse()` built that index, which took time exponential in the depth of a schema whose structs share nested structs: about three minutes for 24 levels. Lookups and `parse()` now take time linear in the schema, and find the same fields.
- A `SchemaRegistry` built from `parse_schema()` without an engine writes its declarations back as the npm and Go packages write theirs: constraints in the order the schema wrote them and any added ones after, by key, a float as a float literal where one can stand, and an integer outside the `Int` range as an exact float where a float can stand. `export_schema()` raises `SchemaValidationError` for anything schema text cannot say, such as a name that is not a name or is a reserved word, a type that does not parse, a string with a quote or a line break, or a number no literal can hold where it is. Before, it wrote such text as it was, so `'it's'` came out unquoted and the result did not load.

### SQL targets

- An expression whose type is not `Bool` raises `UnsupportedExpressionError`; it compiled before.
- A struct or list field needs a column mapping, as nested fields already did.
- Presence tests render as `IS NULL` and `IS NOT NULL`.
- `UnsupportedExpressionError` has the code `unsupported`.
- A long `and` or `or` chain renders without recursion; it raised `RecursionError` before.

### Removed internals

These modules and classes held the old implementation and are gone: `amino.rules.parser`, `amino.rules.compiler`, `amino.schema.validator`, `amino.operators.standard`, `amino.operators.registry.OperatorRegistry`, `amino.runtime.evaluator`, and `amino.runtime.validator`. `CompiledRules` takes new constructor arguments; get one from `Engine.compile()`. `amino.schema.parser.parse_schema()` and `SchemaRegistry` remain.

### Added

`CompiledRules.outcomes()`, `Outcome`, `Diagnostic`, `MatchResult.diagnostics`, `Engine.freeze()`, `ConfigError`, `PresenceTest`, `LANGUAGE_VERSION`, `code` and `offset` on every error, and `optional` on function parameters and results in `amino.schema.ast`.
