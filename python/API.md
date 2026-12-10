# API Reference

Everything public is importable from `amino` except the SQL backends, which live under `amino.backends` so that importing `amino` never touches a database driver.

The package runs on the Rust core in [`../rust/amino-core`](../rust/README.md), through a compiled extension, `amino._native`. Parsing, type checking, record validation, and evaluation all happen there, so they follow [SPEC.md](../spec/SPEC.md) exactly as the core does. Rule sets, match modes, and the SQL targets are written in Python.

`amino.LANGUAGE_VERSION` is the language version the package implements, such as `"0.2"`. [CHANGELOG.md](CHANGELOG.md) lists what changed from the pure-Python version.

## `load_schema()`

```python
engine = amino.load_schema(
    source,                      # str: path to a .amn file, or schema text
    *,
    funcs=None,                  # dict[str, Callable]
    rules_mode="strict",         # accepted; has no effect
    decisions_mode="loose",      # "strict" | "loose"
    operators="standard",        # "standard" | "minimal" | list[str]
) -> Engine
```

- `source`: if it names a readable file, the file is read as UTF-8 and parsed; otherwise the string itself is. Raises `SchemaParseError` at once. Raises `SchemaValidationError` at once for a schema that no later registration could make valid, such as one with a duplicate name. A schema that refers to a type nobody has registered yet, and would be valid once it is, is validated when registration closes, since `register_type()` may still add the type ([SPEC.md §5.7](../spec/SPEC.md#57-custom-types)). With more than four unregistered type names, only a duplicate name is raised at once.
- `funcs`: implementations for functions declared in the schema. Same as calling `add_function()` for each. Names the schema does not declare are ignored.
- `rules_mode`: accepted for compatibility. An expression with a type error always raises `TypeMismatchError`.
- `decisions_mode`: `"strict"` raises `DecisionValidationError` on a non-conforming record. `"loose"` makes each non-conforming field missing, adds a warning naming its path to `MatchResult.warnings`, and evaluates on what remains ([SPEC.md §8.5](../spec/SPEC.md#85-validation-modes)).
- `operators`: the operator preset. See [expression-language.md](../docs/expression-language.md#operator-presets). An unknown preset name, or a list naming a token that is not a built-in operator, raises `ConfigError`.

## Registration

Registration closes at the first `parse()`, `compile()`, `eval()`, `export_schema()`, or `freeze()`. After that any of the methods below raises `EngineAlreadyFrozenError`.

### `add_function()`

```python
engine.add_function(name: str, fn: Callable) -> None
```

Provides the implementation for a function declared in the schema. `fn` gets one argument per declared parameter: the value, already converted to the parameter's type, or `None` for an optional parameter whose argument is missing or omitted. A struct arrives as a dict with every field of its struct, `None` for a missing one, and a list as a list. It is not called when a required argument is missing; the call is then unknown.

It must return a value of the declared result type, or `None` when the result type is optional. An `Exception`, a value of another type, or `None` for a required result makes the call an evaluation error ([SPEC.md §9.5](../spec/SPEC.md#95-function-calls)). An exception that is not an `Exception`, such as `KeyboardInterrupt` or `SystemExit`, stops the evaluation and propagates. SQL targets emit the name and expect the database to define it.

The engine holds the callables you register in a way Python's garbage collector can see, so a callable that refers back to its engine, such as a bound method of an object that owns the engine, does not keep the engine alive.

### `register_type()`

```python
engine.register_type(name: str, base: str, validator: Callable[[object], bool]) -> None
```

Makes `name` usable as a type in the schema and in operator signatures. `base` is one of `"Str"`, `"Int"`, `"Float"`, `"Bool"`. `validator` runs during decision validation on a value of the base type; an `Exception` counts as a rejection.

Raises `SchemaValidationError`, with the code `config`, for a `base` that is not one of those, or a name that cannot be a custom type: one that is not a name, a reserved word, a primitive or reserved type name, or already a custom type of the engine, including the built-in ones ([SPEC.md §5.7](../spec/SPEC.md#57-custom-types)).

Built-in custom types: `ipv4`, `ipv6`, `cidr`, `email`, `uuid`, all with base `Str`.

### `register_operator()`

```python
engine.register_operator(
    *,
    symbol: str | None = None,       # "|", "~", "^"
    keyword: str | None = None,      # "precedes", "overlaps"
    kind: str = "infix",             # "infix" | "prefix"
    fn: Callable,
    binding_power: int,
    associativity: str | None = None,  # "left" | "right" | "none"
    input_types: tuple[str, ...],    # ("Int", "Int"), ("ipv4", "cidr")
    return_type: str = "Bool",
) -> None
```

Exactly one of `symbol` or `keyword`, an `associativity` of `"left"`, `"right"`, or `"none"`, and a positive integer `binding_power`; anything else raises `ConfigError`, which is a `ValueError` too. A `kind` other than `"infix"` or `"prefix"` raises `OperatorConflictError` ([SPEC.md §6.5](../spec/SPEC.md#65-custom-operators-and-derived-grammars)). Without `associativity`, an infix operator takes the associativity of the operators already at its binding power, such as `"none"` at 40 with the comparisons, and is otherwise left-associative.

`input_types` and `return_type` name types as schema text writes them. `input_types` has a default for compatibility, `("*", "*")`, but the `*` wildcard raises `ConfigError`; a type the schema does not know raises `ConfigError` when registration closes. The same token with other input types is an overload, and the type check picks a definition by the operand types as [SPEC.md §7.5](../spec/SPEC.md#75-overloads-and-custom-operators) says. A registration [SPEC.md §6.5](../spec/SPEC.md#65-custom-operators-and-derived-grammars) forbids raises `OperatorConflictError`: a second definition with the same input types, a built-in token with another binding power or associativity, or a binding power another operator uses with another fixity or associativity.

`fn` gets the operand values converted as function arguments are, and must return a value of `return_type`. It is not called when an operand is unknown or an error. Exceptions behave as they do for functions. Custom operators run on the Python target only; SQL targets raise `UnsupportedExpressionError`.

### `freeze()`

```python
engine.freeze() -> None
```

Closes registration and finishes validating the schema against the final set of custom types. Raises `SchemaValidationError` for an invalid schema, and leaves registration open in that case.

## Parsing

### `parse()`

```python
engine.parse(text: str) -> Expression
```

Parses and type-checks one expression. Closes registration. Raises `RuleParseError` for a syntax error, an unknown field, function, or operator, or an expression past the length or depth limit, and `TypeMismatchError`, a subclass, for a type error. The error's `code` says which ([SPEC.md §11](../spec/SPEC.md#11-error-codes)). The returned `Expression` can be given to any target.

### `Expression`

```python
expr.ast           # RuleAST: .root (a node) and .return_type
expr.schema        # SchemaRegistry
expr.types         # TypeRegistry
expr.base_type(type_name: str) -> str   # "email" -> "Str"; primitives return themselves
```

Frozen dataclass. `expr.schema.export_schema()` returns the same text as `Engine.export_schema()`, so a target can export the schema it compiles against. Node types are in `amino.rules.ast`: `Literal`, `Variable`, `UnaryOp`, `BinaryOp`, `FunctionCall`, and `PresenceTest` for `x is missing` and `x is not missing`. Each carries `type_name`, the static type as SPEC.md names it: `Int`, `ipv4`, or `List[Int|Float]` for the list literal `[1, 2.5]`. `UnaryOp.fn` and `BinaryOp.fn` are the implementation of the custom operator the type check selected, or `None` for a built-in operator.

### `export_schema()`

```python
engine.export_schema() -> str
```

The schema as `.amn` text that denotes the same schema ([SPEC.md §5.10](../spec/SPEC.md#510-schema-export)): structs, then fields, then functions, one declaration per line. Closes registration.

## Python target

### `eval()`

```python
engine.eval(rules: list[dict], decision: dict, match: dict | None = None) -> MatchResult
```

Parse, compile, and evaluate in one call. Convenient for one-offs. For repeated evaluation use `compile()`.

### `compile()`

```python
engine.compile(rules: list[dict], match: dict | None = None) -> CompiledRules
```

Rule dict format:

```python
{"id": ..., "rule": "credit_score < 600", "ordering": 1, ...}
```

`id` is required and must be unique within the set. `rule` is the expression text. `ordering` is used by `first` mode. Any other keys are kept as metadata.

Only a `Bool` expression can match a record, so a rule of another type raises `TypeMismatchError` ([SPEC.md §9.8](../spec/SPEC.md#98-matching)). In `score` mode a rule may also be `Int` or `Float`, or a custom type based on one, and its value adds to the score.

### `CompiledRules`

```python
compiled.eval(decisions: list[dict]) -> list[MatchResult]
compiled.eval_single(decision: dict) -> MatchResult
compiled.outcomes(decisions: list[dict]) -> list[dict[Any, Outcome]]
```

Immutable. To change rules, compile again and swap the reference.

`outcomes()` reports each rule's outcome for each decision: one dict per decision, from rule id to `Outcome` ([SPEC.md §9.7](../spec/SPEC.md#97-reporting-outcomes)). In strict decisions mode it raises `DecisionValidationError` as `eval()` does.

Keys a decision has that the schema does not declare are ignored, whatever their values. A declared field whose value has no JSON form, such as a `UUID` object, does not conform: loose mode makes it missing with a warning, and strict mode raises `DecisionValidationError`. While the core validates and evaluates a batch, it releases the GIL, taking it back only to call a registered callable.

### `Outcome`

```python
outcome.kind      # "value", "unknown", or "error"
outcome.value     # the value, for "value"
outcome.code      # "evaluation", for "error"
outcome.message   # what failed, for "error"
```

A named tuple. A missing value makes an outcome unknown; a failing function or custom operator makes it an error ([SPEC.md §9](../spec/SPEC.md#9-evaluation)).

### Match config

```python
{"mode": "all"}                                                  # default
{"mode": "first", "key": "ordering", "order": "asc"}
{"mode": "inverse"}
{"mode": "score", "aggregate": "sum", "threshold": 0.7}
```

A rule matches when its outcome is `True`; unknown and error never match. In `score` mode a `True` adds 1 and an `Int` or `Float` value adds itself. See [targets.md](../docs/targets.md#match-modes).

### `MatchResult`

```python
result.id         # the decision's "id" key, or None
result.matched    # list of rule ids (all, first, and score-with-threshold modes)
result.excluded   # list of rule ids that did not match (inverse mode)
result.score      # aggregate (score mode), else None
result.warnings   # list[str] from loose decisions mode
result.diagnostics  # list[Diagnostic], the same warnings with their code and field
```

### `Diagnostic`

```python
d.code      # "record_validation"
d.field     # the field path loose mode made missing, such as "customer.tier"
d.message   # the text in MatchResult.warnings
```

A named tuple.

## SQL targets

```python
from amino.backends import Query, SQLBackend, ParamSink, UnsupportedExpressionError
from amino.backends.postgres import PostgresBackend
from amino.backends.clickhouse import ClickHouseBackend
```

### `PostgresBackend`, `ClickHouseBackend`

```python
backend = PostgresBackend(columns: dict[str, str] | None = None)
backend.compile(expr: Expression) -> Query
```

`columns` maps a field path to a SQL fragment rendered verbatim. Required for nested struct fields, and for a struct or list field in a presence test. Raises `UnsupportedExpressionError`, with the code `unsupported`, for anything the backend cannot render: an expression whose type is not `Bool`, a custom operator, a list literal anywhere but the right of `in` or `not in`, or a struct or list field with no mapping. Presence tests render as `IS NULL` and `IS NOT NULL`. Function calls are emitted by name, which [SPEC.md §10.4](../spec/SPEC.md#104-unsupported-constructs) does not allow yet.

### `Query`

```python
q.sql      # str, a predicate suitable for a WHERE clause
q.params   # list for Postgres, dict for ClickHouse
```

Frozen dataclass.

### `SQLBackend`

Abstract base. Subclass and implement `quote_ident()`, `new_params()`, `render_in()`, `render_contains()`. Optionally override `render_not_in()`. See [targets.md](../docs/targets.md#writing-a-target).

## Errors

All subclass `AminoError`, which carries `message`, `field`, `expected`, `got`, `code`, and `offset`. `code` is the error code of [SPEC.md §11](../spec/SPEC.md#11-error-codes); a class with a single code sets it when none is given, and `RuleParseError` has whichever of its codes applies. `offset` is where in the text the error is, counted in characters. `DecisionValidationError.field` is the first field path that did not conform.

| Error | Raised when |
|---|---|
| `SchemaParseError` | `.amn` text has a syntax error (`schema_parse`) |
| `SchemaValidationError` | the schema breaks a rule of SPEC.md §5.8 (`schema_validation`), or `register_type()` is given a name that cannot be a custom type |
| `RuleParseError` | an expression has a syntax error, names an unknown field, function, or operator, or passes a limit |
| `TypeMismatchError` | a subclass of `RuleParseError`: an expression has a type error, or a rule's type cannot match (`type_mismatch`) |
| `DecisionValidationError` | a record fails validation in strict decisions mode (`record_validation`); `field` names the first failing path |
| `RuleEvaluationError` | not raised: an evaluation error is an outcome, reported by `outcomes()` |
| `UnsupportedExpressionError` | a target cannot render part of an expression (`unsupported`) |
| `OperatorConflictError` | an operator registration SPEC.md §6.5 forbids (`operator_conflict`) |
| `EngineAlreadyFrozenError` | registration after registration closed |
| `ConfigError` | an option or registration the core refuses, such as an unknown operator in a preset list (`config`); also a `ValueError` |
