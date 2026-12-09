# Expression Language Reference

This guide explains the expression language with examples. The normative definition is [spec/SPEC.md](../spec/SPEC.md): §6 for syntax and operators, §7 for typing, §9 for evaluation. Where this guide and the spec disagree, the spec governs.

An amino expression is a single, side-effect-free condition over one record, written against a schema. It is the language under features like rules engines and query boxes, so it is one fixed grammar: a developer supplies vocabulary through the schema (fields, types, functions, custom operators) but not syntax. A fixed grammar is what lets features share the language, lets it be implemented in more than one host, and lets it be safe to accept from untrusted users. See [ADR 005](adr/005-one-language-for-user-written-conditions.md).

The same expression can be evaluated in-process or compiled to SQL. Which happens is a property of the target, not the expression. See [targets.md](targets.md).

```
credit_score < 600 and state_code in ['CA', 'NY']
customer.billing_address.city = 'Austin'
toxicity_score(content.text) > 0.9 or not moderated
```

## Atoms

**Field references** resolve against the schema. Dot notation traverses struct fields. An identifier that is not in the schema is a parse error.

```
age
customer.billing_address.city
```

**Literals** come in five kinds. There is no escape mechanism in strings, so a string literal cannot contain a single quote. This is a known limitation tracked in ADR 005.

```
'San Francisco'     # Str, single-quoted
600                 # Int
600.0               # Float, tried before Int
true / false        # Bool
['a', 'b', 'c']     # List, literals only, used on the right of in / not in
```

**Function calls** are `identifier(` followed by comma-separated expressions and `)`. Arguments are full expressions. The function must be declared in the schema; see [Type checking](#type-checking) for the current state of that rule.

```
validate_address(customer.billing_address)
score_customer(id, tier)
```

**Parentheses** group explicitly.

```
(age >= 18 and age <= 65) or vip
```

## Operators

Every operator has a binding power (higher binds tighter), an associativity, and a type signature. [SPEC.md §6.3](../spec/SPEC.md#63-standard-operator-set) has the normative table. Built-in operators and their binding powers:

| Operator | Kind | Binding power | Signature |
|---|---|---|---|
| `or` | infix | 10 | `(Bool, Bool) -> Bool` |
| `and` | infix | 20 | `(Bool, Bool) -> Bool` |
| `not` | prefix | 30 | `(Bool) -> Bool` |
| `in`, `not in` | infix | 40 | `(T, List) -> Bool` |
| `=`, `!=` | infix | 40 | `(T, T) -> Bool` |
| `>`, `<`, `>=`, `<=` | infix | 40 | `(T, T) -> Bool` |
| `contains` | infix | 40 | `(Str, Str) -> Bool` |
| `is missing`, `is not missing` | postfix | 40 | `(T) -> Bool` |

Comparison and membership operators share binding power 40 and do not chain: `a = b = c` and `1 < score < 10` are syntax errors. Write `1 < score and score < 10`, or `(a = b) = c` if that is really what you mean. The hosts still accept chains today; the corpus marks it. SQL targets emit parentheses around every binary node so precedence never depends on the database.

`and`, `or`, `not`, parentheses, literals, field references, and function calls are the irreducible minimum. They are present in every operator preset and cannot be removed.

### Operator presets

Chosen at `load_schema()` time with the `operators` argument.

| Preset | Operators |
|---|---|
| `'standard'` (default) | everything in the table above |
| `'minimal'` | `and`, `or`, `not` only |
| a `list[str]` | the named built-ins, plus `and`, `or`, `not` always |

`'minimal'` exists for domains that want an entirely custom operator vocabulary, such as `A precedes B and C precedes D`, while keeping compound rules.

### Keyword operators versus function calls

`identifier(` is always a function call. An identifier in infix position that is not followed by `(` is a keyword operator. `precedes` as an operator and `precedes(a, b)` as a function can coexist.

### Custom operators

Registered before the first `parse()`, `compile()`, or `eval()`. See [python/API.md](../python/API.md#register_operator) for the full signature.

```python
engine.register_operator(
    keyword="precedes", fn=event_precedes, binding_power=40,
    input_types=("Str", "Str"), return_type="Bool",
)
engine.register_operator(
    symbol="~", kind="prefix", fn=bitwise_not, binding_power=50,
    input_types=("Int",), return_type="Int",
)
```

Exactly one of `symbol` or `keyword`. `kind` is `'infix'` or `'prefix'`. A `'postfix'` kind is accepted by the API but is not implemented; the operator is parsed as infix. An infix operator's associativity is `'left'`, `'right'`, or `'none'`; left out, it is the associativity of the operators already at its binding power, so `'none'` at 40, beside the comparisons. [SPEC.md §6.5](../spec/SPEC.md#65-custom-operators-and-derived-grammars) lists the registrations that conflict.

A custom operator has a Python implementation, so only the Python target can execute it. SQL targets raise `UnsupportedExpressionError` when they encounter one. Other host implementations validate it from its signature alone, which is why `input_types` and `return_type` are required.

## Type checking

Parsing resolves every node's type from the schema and annotates the AST. The root's type is the expression's result type: `Bool` for a predicate, `Int` or `Float` for a scoring expression.

[SPEC.md §7](../spec/SPEC.md#7-typing) defines the rules every host must apply. The Python host applies all of them, since it runs the Rust core; the Go and TypeScript hosts apply most of them. A type error raises `TypeMismatchError`, and an unknown field, function, or operator raises `RuleParseError` with the code `unknown_field`, `unknown_function`, or `unknown_operator`. So `name = 5` on a `Str` field, `score contains 'x'` on an `Int` field, and a call to a function the schema does not declare are all rejected when the expression is parsed.

An operator token with several definitions, built-in and custom, picks one by the operands' types ([SPEC.md §7.5](../spec/SPEC.md#75-overloads-and-custom-operators)). This is how a domain can give `<` a different implementation for `ipv4` operands.

`rules_mode` on `load_schema()` was designed to switch between raising and warning on type mismatches. It is accepted for compatibility and has no effect: a type mismatch always raises.

## Result types

An expression usually has type `Bool`. Expressions of type `Int` or `Float` are valid and are used by the Python target's `score` match mode, where a true `Bool` rule adds `1`. Only a `Bool` expression can match a record, so the Python target rejects a rule of another type in every other mode; the Go and TypeScript hosts still treat other values as true or false. SQL targets accept only `Bool` roots since they produce a `WHERE` predicate.

## Missing values and errors

A comparison with a missing field is neither true nor false but unknown, as in SQL, and an expression matches a record only when it is true. So `not (score > 5)` does not match a record with no `score`, and neither does `score > 5`. Use `score is missing` or `score is not missing` to ask about the field itself:

```
status != 'closed' or status is missing
```

When a function fails, the expression's outcome is an error, never a match, and the evaluator reports it. [SPEC.md §9](../spec/SPEC.md#9-evaluation) has the full rules. The Python host follows them; the Go and TypeScript hosts do not implement them or the presence test yet, and the corpus marks each case they fail.

## What is deliberately absent

These are not missing features. Leaving them out is what keeps the language small enough to share across features, reimplement in another host, and accept from untrusted users.

- No assignment, variables, or `let`.
- No loops or recursion.
- No user-defined functions inside the language. Functions are declared in the schema and implemented by the developer.
- No interpolation. (String escapes are missing too, but that is an open issue, not a decision: [SPEC.md §15](../spec/SPEC.md#15-open-issues).)
- No statements. One expression is the whole program.
- No projection, ordering, or aggregation. The expression says which records qualify, not what to return.

## Grammar

[spec/grammar/rules.peg](../spec/grammar/rules.peg) is the complete, normative grammar for the standard operator set, with one rule per row of the binding-power table above. [SPEC.md §6.4 and §6.5](../spec/SPEC.md#6-expression-language) say how presets and custom operators relate to it. `just check-spec` checks the [conformance corpus](../spec/conformance/README.md) against it.

The grammar is a little stricter than the hosts' tokenizers today: it rejects a space between a function name and `(`, spaces around the `.` of a field path, list elements without commas, and `not` as the operand of a comparison (`active = not done`; write `active = (not done)`).
