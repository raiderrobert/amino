# Amino Language Specification

**Status**: Draft
**Version**: 0.1
**Date**: 2026-12-06
**Decision record**: [ADR 007](../docs/adr/007-the-specification-is-normative.md)

This document specifies Amino language version 0.1: the schema language, the expression language, how expressions are typed and evaluated against records, and what a SQL target must preserve. It is normative for every implementation, including any reference implementation. Its audience is people implementing Amino and people reviewing changes to the language.

The specification consists of this document, the grammars [`grammar/schema.peg`](grammar/schema.peg) and [`grammar/rules.peg`](grammar/rules.peg), and the conformance corpus in [`conformance/`](conformance/README.md).

## 1. Introduction

Amino is a small expression language for conditions over records. A developer writes a **schema** that declares the fields, structs, types, and functions available. Users write **expressions** against that schema. An implementation checks each expression against the schema, then either evaluates it against records in process or compiles it for a database.

| Component | What it is | Defined in |
|---|---|---|
| Schema language | The text that declares fields, structs, constraints, and functions | §5, `grammar/schema.peg` |
| Expression language | The text of one condition, written against a schema | §6, `grammar/rules.peg` |
| Typing | The static rules that accept or reject an expression before it runs | §7 |
| Records | The data an expression is applied to, and when a record conforms to a schema | §8 |
| Evaluation | The value of an expression for one record, including missing values | §9 |
| SQL targets | What a translation to SQL must preserve | §10 |
| Error codes | The names every implementation reports for each kind of rejection | §11 |

### 1.1 Out of scope

- **Host APIs.** Function names, option names, match modes (`all`, `first`, `inverse`, `score`), and how results are returned are each host's own. This document constrains what those APIs accept and compute, not how they are called.
- **Column mapping.** How a SQL target maps field paths to columns is target configuration (§10.4).
- **Custom type validators and function implementations.** These are developer code. This document defines when they are invoked and what their results mean (§5.7, §9.5).
- **Trust in schemas.** Schemas, column mappings, and registrations come from the developer and are trusted (§12).
- **Sequencing, mutation, projection, ordering, and aggregation.** Amino says which records qualify. [ADR 005](../docs/adr/005-one-language-for-user-written-conditions.md) lists these as non-goals. Aggregates are recorded as an open issue (§15).

## 2. Conventions

### 2.1 Requirement keywords

The key words MUST, MUST NOT, REQUIRED, SHOULD, SHOULD NOT, RECOMMENDED, MAY, and OPTIONAL are to be interpreted as described in RFC 2119 and RFC 8174 when, and only when, they appear in all capitals.

### 2.2 Normative and non-normative content

Sections 2 to 12, including their tables, and the two grammar files are normative. Within them, code blocks of examples and paragraphs labelled "Example:", "Note:", or "Rationale:" are non-normative. Sections 1, 13, 14, and 15 and Appendix A are non-normative.

Where the grammar and the prose of this document disagree about what text is syntactically well formed, the grammar governs. Prose governs everything else: typing, evaluation, limits, and error codes.

### 2.3 Grammar notation

The grammars are parsing expression grammars (PEG) in the notation of Ford (2004):

| Notation | Meaning |
|---|---|
| `a <- e` | rule `a` is defined as expression `e` |
| `'x'`, `"x"` | the literal characters `x`, compared case-sensitively |
| `[a-z]` | one character in the class; `\t`, `\n`, `\r`, `\uXXXX`, and `\UXXXXXXXX` are escapes |
| `.` | any one character |
| `e1 e2` | sequence |
| `e1 / e2` | ordered choice: `e2` is tried only if `e1` fails |
| `e*`, `e+`, `e?` | zero or more, one or more, optional; all are greedy and do not backtrack |
| `!e`, `&e` | negative and positive lookahead; consume nothing |
| `#` | a comment to the end of the line |

A text is well formed when the first rule of the grammar matches the entire text. Characters are Unicode scalar values. The first rule of `schema.peg` is `schema`; the first rule of `rules.peg` is `expression`. A rule defined in both files has the same definition in both.

Note: PEG is unambiguous by construction, so each well-formed text has exactly one parse. The precedence and associativity in §6.3 are those of that parse.

### 2.4 Terminology

- **schema text**: text that matches `schema` in `schema.peg`.
- **schema**: the declarations a schema text denotes, after validation (§5.8).
- **expression text**: text submitted as an expression.
- **expression**: an expression text that an expression validator accepted (§7).
- **record**: one item of data an expression is applied to (§8.1).
- **field path**: a top-level field name, or a field name followed by `.` and a field path of the struct it has as its type (§5.9).
- **base type**: for a primitive type, itself; for a custom type, the primitive it is registered with (§5.7).
- **operator set**: the operator definitions an engine has (§6.3–§6.5).
- **preset**: a named or listed choice of which built-in operators an engine enables (§6.4).
- **engine**: one schema with its registered custom types, operator set, and function implementations, fixed before the first expression is processed.
- **host**: an implementation of Amino in one programming language.
- **target**: the part of a host that turns an expression into something that runs: an evaluator or a SQL target.
- **unknown**: the result of a subexpression whose value cannot be determined for a record because a value it needs is missing or failed to compute (§9.1). For an expression of type `Bool`, unknown is the third truth value.
- **missing**: said of a field path whose value in a record is absent, null, or removed by record validation (§8.5).
- **evaluation error**: a failure inside a function or custom operator implementation, or a result that does not conform to its declared type (§9.7).
- **reserved word**: a name in the list in §4.3.
- **binding power**: a positive integer that orders operators by precedence; a higher number binds tighter.

## 3. Conformance

### 3.1 Roles

An implementation takes one or more of these roles:

| Role | Does | Includes |
|---|---|---|
| Schema processor | Reads schema text and reports a schema or an error | none |
| Expression validator | Parses and type-checks expression text against an engine and reports the result type or an error | schema processor |
| Evaluator | Validates records against a schema and evaluates expressions against them in process | expression validator |
| SQL target | Compiles an expression to a SQL predicate and its parameters | expression validator |

Example: the TypeScript host in a browser is an expression validator. A service that filters rows in Postgres is an expression validator and a SQL target.

### 3.2 Conformance clauses

A conforming schema processor satisfies every requirement of §4, §5, and §11 that applies to schema text.

A conforming expression validator satisfies §4, §6, §7, and §11, and the requirements of a schema processor.

A conforming evaluator satisfies §8 and §9, and the requirements of an expression validator.

A conforming SQL target satisfies §10, and the requirements of an expression validator.

Every conforming implementation passes every case in the conformance corpus that applies to its roles (§3.3), and reports errors with the codes in §11.

An implementation that has not yet met a requirement is non-conforming in that respect. §3.4 says how that state is recorded.

### 3.3 Conformance corpus and grammar check

The corpus in `conformance/` is the executable part of this specification. Its format is defined in [`conformance/README.md`](conformance/README.md). It holds:

- schema cases: schema text that is accepted, or rejected with `schema_parse` or `schema_validation`;
- parse cases: expression text that is accepted with a result type, or rejected with an error code;
- eval cases: records and expressions, with the records each expression matches.

An implementation MUST run every corpus case for its roles and MUST report a case as failing when its result differs from the case.

`scripts/check_grammar.py` checks the corpus against the grammars. It builds parsers from `schema.peg` and `rules.peg` with a pinned PEG library and requires that:

1. every accepted schema text, every schema text of a parse or eval file, and every schema text of a semantic reject case matches `schema`;
2. every other rejected schema text does not match `schema`;
3. every accepted expression text, every expression text of an eval case, and every expression text of a semantic reject case matches `expression`;
4. every other rejected expression text does not match `expression`;
5. every reject case whose error is neither `syntax` nor `schema_parse` is marked semantic;
6. rules defined in both grammar files have identical definitions.

A case is **semantic** when the grammar alone cannot decide it: the text is well formed, and a rule outside the grammar rejects it. Examples are an unknown field (§6.2), a type mismatch (§7), a limit (§6.6), and an integer literal outside the `Int` range (§4.4).

A change to this document, the grammars, or the corpus MUST leave the grammar check passing.

### 3.4 Disagreements

When an implementation and this specification disagree, the implementation is wrong or the specification has a gap. Neither the implementation nor any reference implementation decides which. The disagreement is resolved in this order:

1. If the specification is silent or ambiguous, the specification is changed first, in a pull request that also adds or changes corpus cases.
2. Otherwise the corpus case stands, and the implementation records an expected failure for that case, with a reason, using the case's `xfail` map.
3. The implementation is fixed and removes its marker.

A corpus case MUST NOT be changed to match an implementation unless this specification is changed in the same pull request.

### 3.5 Versions and changes

This document specifies Amino language version 0.1. Until version 1.0, any change MAY change which texts are accepted or what they mean; each such change increments the minor version. From 1.0, a change that makes previously accepted text rejected, or changes its meaning, increments the major version.

A change to the language lands in this order: this document; the grammars, if the syntax changes; the corpus, with cases that fail on the old behavior and `xfail` markers for each host that does not have the new behavior yet; then each host.

### 3.6 Reference implementations

A reference implementation is a host that the project keeps complete and current as a working example. Python is the reference implementation today. A Rust implementation is planned to replace it; see ADR 007.

A reference implementation MUST conform to this specification and has no authority to decide behavior. Where it disagrees with this specification, §3.4 applies to it as to any other host.

## 4. Lexical rules

This section is normative.

### 4.1 Text

Schema text and expression text are sequences of Unicode scalar values. An implementation that receives either as bytes MUST decode them as UTF-8, and MUST reject bytes that are not valid UTF-8 with `schema_parse` or `syntax` respectively.

### 4.2 Whitespace and line terminators

Whitespace is the space (U+0020) and the horizontal tab (U+0009). Whitespace MAY appear between tokens wherever the grammars allow it, and has no meaning beyond separating tokens.

Expression text MUST NOT contain a line terminator. Schema text uses line terminators CR LF, LF, and CR to separate lines.

### 4.3 Names and reserved words

A name is an ASCII letter or `_`, followed by ASCII letters, digits, and `_` (rule `name`). Names are case-sensitive.

These are reserved words in both languages, under every operator preset:

```
and  contains  false  in  not  or  true  struct  List
```

A name that is a reserved word is not an `identifier`. A schema MUST NOT use a reserved word as the name of a field, struct, parameter, or function; a schema processor MUST reject such a schema with `schema_parse`. An expression validator MUST reject a reserved word used as an operand with `syntax`.

Keywords are case-sensitive: `AND` is a name, not the operator `and`.

### 4.4 Literals

The same literal forms are used in expressions and in schema constraint values.

| Literal | Grammar rule | Type | Value |
|---|---|---|---|
| Integer | `integer` | `Int` | The decimal integer written, with an optional leading `-`. Leading zeros are permitted and do not change the value. |
| Float | `float` | `Float` | The IEEE 754 binary64 value nearest to the decimal number written, rounding ties to even. |
| String | `string` | `Str` | The scalar values between the single quotes. |
| Boolean | `boolean` | `Bool` | `true` or `false`. |
| List | `list` | list of its element types | The elements in order. Elements are literals, including lists. |

An integer literal MUST denote a value from −2^63 to 2^63−1. A float literal MUST round to a finite value. An expression validator MUST reject a literal outside these ranges with `syntax`; a schema processor MUST reject one with `schema_parse`.

A string literal cannot contain `'`, or a control character other than the tab. There is no escape mechanism.

A float literal has digits on both sides of the `.` and no exponent. `.5`, `5.`, and `1e3` are not literals.

Note: string escapes are an open issue (§15).

## 5. Schema language

This section is normative. Schema text MUST match `schema` in `schema.peg`; a schema processor MUST reject text that does not with `schema_parse`.

### 5.1 Structure

A schema text is a sequence of lines. A line is empty, a comment, a declaration, or a declaration followed by a comment. A struct declaration MAY span several lines; every other declaration is one line. A line holds at most one declaration.

A comment starts with `#` and runs to the end of the line.

The order of declarations has no meaning. A struct MAY be used before it is declared.

```
# Loan application
amount: Int
state_code: Str
credit_score: Int {min: 300, max: 850}
email: Str?
contact: email
tags: List[Str]

struct Address { street: Str, city: Str }
billing: Address

risk_model: (score: Int, amount: Int) -> Float
```

### 5.2 Field declarations

A field declaration is a name, `:`, a type, and an optional constraint block (rule `field_def`). It declares a top-level field, or a struct field when it appears inside a struct.

### 5.3 Types

| Type | Written | Values |
|---|---|---|
| `Int` | `Int` | Integers from −2^63 to 2^63−1 |
| `Float` | `Float` | Finite IEEE 754 binary64 values |
| `Str` | `Str` | Sequences of Unicode scalar values |
| `Bool` | `Bool` | `true`, `false` |
| List | `List[T]`, or `List[T1\|T2]` for a union of element types | Sequences whose every element is a value of one of the element types |
| Struct | the struct's name | Records of the struct's fields (§5.4) |
| Custom type | the custom type's name | Values of its base type that its validator accepts (§5.7) |

`Int`, `Float`, `Str`, and `Bool` are the primitive types. A type name that is not a primitive type MUST name a struct declared in the schema or a custom type registered with the engine.

A trailing `?` marks a type optional:

| Where | Meaning |
|---|---|
| A field's type | The field MAY be absent or null in a record. |
| A list element type | An element MAY be null. |
| A parameter's type | The argument MAY be omitted, or MAY be unknown (§9.5). |
| A function's result type | The function MAY return null, which is unknown (§9.5). |

### 5.4 Structs

A struct declaration is `struct`, a name, and a brace-delimited list of field declarations (rule `struct_def`). Fields are separated by commas, line terminators, or both. A trailing comma is permitted.

A struct is a type. It MAY be used as the type of a field, a list element, a parameter, or a function result.

### 5.5 Functions

A function declaration is a name, `:`, a parenthesized list of parameters, `->`, and a result type (rule `func_def`). Each parameter is a name, `:`, and a type.

A declared function is the only way an expression can cause developer code to run. Its implementation is supplied through the host API. An engine MAY have a declared function with no implementation; calling it is an evaluation error (§9.5).

### 5.6 Constraints

A constraint block is a brace-delimited, comma-separated list of `key: value` pairs after a field's type (rule `constraints`). Every constraint in a block MUST hold for a value to conform (§8.3). A constraint on an optional field applies only when the value is present.

The set of constraint keys is closed:

| Key | Field base type | Value | Holds when |
|---|---|---|---|
| `min` | `Int`, `Float` | number | value ≥ constraint |
| `max` | `Int`, `Float` | number | value ≤ constraint |
| `exclusiveMin` | `Int`, `Float` | number | value > constraint |
| `exclusiveMax` | `Int`, `Float` | number | value < constraint |
| `minLength` | `Str` | non-negative `Int` | length ≥ constraint |
| `maxLength` | `Str` | non-negative `Int` | length ≤ constraint |
| `exactLength` | `Str` | non-negative `Int` | length = constraint |
| `pattern` | `Str` | `Str`, an I-Regexp (RFC 9485) | the whole value matches the pattern |
| `oneOf` | any primitive base | list of literals of the field's base type | value equals one element (§9.4) |
| `const` | any primitive base | literal of the field's base type | value equals the constraint (§9.4) |
| `minItems` | list | non-negative `Int` | element count ≥ constraint |
| `maxItems` | list | non-negative `Int` | element count ≤ constraint |
| `unique` | list | `Bool` | when `true`, no two elements are equal (§9.4) |

Length is the number of Unicode scalar values. "Number" means an integer or float literal; an `Int` literal used with a `Float` field, or the reverse, is compared by mathematical value.

A schema processor MUST reject with `schema_validation`: an unknown key; a key used with a field whose type it does not apply to; a value of the wrong kind; a `pattern` that is not a valid I-Regexp; a key repeated in one block; and a constraint block on a struct-typed field.

### 5.7 Custom types

A custom type is registered with an engine through the host API. It has a name, a base type that is one of the primitive types, and a validator that accepts or rejects a value of the base type. A host MUST reject the registration of a custom type whose name is not a name, is a reserved word or a primitive type name, or is already a custom type of the engine.

Rules 3 and 4 of §5.8 are checked against the custom types the engine has when it parses its first expression.

Every engine has these built-in custom types, all with base type `Str`:

| Name | A value conforms when it is |
|---|---|
| `ipv4` | an `IPv4address` as defined in RFC 3986 §3.2.2 |
| `ipv6` | an `IPv6address` as defined in RFC 3986 §3.2.2 |
| `cidr` | an `IPv4address`, `/`, and a decimal prefix length from 0 to 32 without leading zeros; or an `IPv6address`, `/`, and a decimal prefix length from 0 to 128 without leading zeros. Address bits beyond the prefix MAY be set. |
| `email` | one or more characters that are neither `@` nor whitespace, then `@`, then one or more such characters, then `.`, then one or more such characters, and nothing else |
| `uuid` | 8, 4, 4, 4, and 12 hexadecimal digits separated by `-`, in either case (RFC 9562 §4) |

For `email`, whitespace means a character with the Unicode `White_Space` property.

### 5.8 Schema validation

After a schema text parses, a schema processor MUST reject it with `schema_validation` if any of the following holds:

1. Two top-level fields, two functions, two structs, or any two of these share a name.
2. Two fields of one struct share a name, or two parameters of one function share a name.
3. A type name is neither a primitive type, a struct declared in the schema, nor a registered custom type.
4. A struct is named like a primitive type or a registered custom type.
5. A struct contains itself, directly or through other structs, through any combination of struct fields, list element types, and optional types.
6. In a function declaration, a required parameter follows an optional one.
7. A constraint violates §5.6.

### 5.9 Field paths

The field paths of a schema are:

- the name of every top-level field;
- for every field whose type, with any `?` removed, is a struct `S`: the field's path, `.`, and each field path of `S`.

A field whose type is a list has no sub-paths. The type of a field path is the type declared for its last segment.

Note: §5.8 rule 5 makes the set of field paths finite.

### 5.10 Schema export

An implementation that exports a schema MUST produce schema text that matches `schema` and denotes a schema with the same fields, structs, types, constraints, and functions. The order of declarations in the export MAY differ from the input.

## 6. Expression language

This section is normative.

### 6.1 Structure

An expression is a single condition over one record. Expression text MUST match `expression` in the grammar of the engine's operator set: `rules.peg` when the engine has no custom operators, or the grammar derived by §6.5 when it has. An expression validator MUST reject text that does not match with `syntax`, subject to the order in §7.7.

Leading and trailing whitespace is permitted. An empty expression is a syntax error.

### 6.2 Operands

| Operand | Grammar rule | Requirement |
|---|---|---|
| Field reference | `field` | MUST be a field path of the schema (§5.9); otherwise the validator MUST reject the expression with `unknown_field`. |
| Literal | `literal` | §4.4 |
| Function call | `call` | MUST name a function declared in the schema; otherwise the validator MUST reject the expression with `unknown_function`. Arguments are full expressions. |
| Group | `group` | A parenthesized expression; parentheses change only grouping. |

A function name is immediately followed by `(`; a field path has no whitespace around its `.` separators.

```
lower(name) = 'bob'          # function call
lower (name) = 'bob'         # INVALID: space before (
customer.address.city        # field reference
customer . address           # INVALID: spaces around .
```

### 6.3 Standard operator set

The built-in operators, their binding powers, fixity, and associativity are given by this table. It is normative data: `rules.peg` is the grammar it derives under §6.5.

| Binding power | Operators | Fixity | Associativity |
|---|---|---|---|
| 10 | `or` | infix | left |
| 20 | `and` | infix | left |
| 30 | `not` | prefix | none |
| 40 | `=`, `!=`, `<`, `>`, `<=`, `>=`, `in`, `not in`, `contains` | infix | left |

A higher binding power binds tighter. `not in` is one operator written as two keywords separated by whitespace.

Consequences of the table, each also a consequence of `rules.peg`:

```
a or b and c                 # a or (b and c)
not a = b                    # not (a = b)
not a and b                  # (not a) and b
a = b = c                    # (a = b) = c
active = not done            # INVALID: a prefix operator is not an operand of a tighter operator
active = (not done)          # valid
```

A prefix operator applies only where an operand at its own level or a looser one is allowed. As the operand of an operator with a higher binding power, it MUST be parenthesized.

### 6.4 Presets

An engine's preset decides which built-in operators are enabled:

| Preset | Enabled built-in operators |
|---|---|
| `standard` | all of §6.3 |
| `minimal` | `and`, `or`, `not` |
| an explicit list of operator tokens | the listed tokens, plus `and`, `or`, and `not` |

In an explicit list, `not in` is its own entry; listing `in` does not enable it. A host MUST reject a list that names a token that is not a built-in operator.

A preset does not change the grammar. Every built-in operator token remains in the grammar under every preset, and the reserved words of §4.3 remain reserved. An expression validator MUST reject an expression that applies a built-in operator the engine has not enabled with `unknown_operator`.

```
score > 1                    # under minimal: well formed, rejected with unknown_operator
```

Rationale: keeping one grammar for every preset means that the syntax a user learns does not depend on the engine, and that a disabled operator gets a specific error instead of a syntax error.

### 6.5 Custom operators and derived grammars

A custom operator is registered with an engine through the host API before the first expression is parsed. Its definition has:

| Property | Value |
|---|---|
| token | a keyword (a name) or a symbol: 1 to 3 characters, each one of `!` `#` `$` `%` `&` `*` `+` `-` `/` `:` `;` `<` `=` `>` `?` `@` `\` `^` `\|` `~` |
| fixity | `infix` or `prefix` |
| binding power | a positive integer |
| associativity | `left` or `right`; infix only |
| input types | one type per operand |
| result type | a type |

A host MUST reject a registration with `operator_conflict` if:

1. its token is a reserved word that is not a built-in operator token;
2. its token is a built-in operator token, and its fixity, binding power, or associativity differs from the built-in operator with that token;
3. its fixity is neither `infix` nor `prefix`;
4. another operator in the engine has the same binding power but a different fixity, or the same binding power and fixity but a different associativity;
5. another definition for the same token and fixity has the same input types.

A registration whose token and fixity match a built-in operator, with the same binding power and associativity, is an overload of that operator (§7.5) and does not change the grammar.

An engine's grammar is derived from the set of operators made of every built-in operator in §6.3 and every custom operator. Let b1 < b2 < … < bn be the distinct binding powers in that set. The derived grammar is `rules.peg` with the rules `expression`, `or_expr`, `and_expr`, `not_expr`, `cmp_expr`, and `cmp_op` replaced by:

```
expression  <- s level_1 s eof
level_k     <- level_k1 (s op_k s level_k1)*        # bk infix, left-associative
level_k     <- level_k1 (s op_k s level_k)?         # bk infix, right-associative
level_k     <- pre_k s level_k / level_k1           # bk prefix
level_n1    <- operand
```

where `level_k1` names level k+1, `level_n1` names level n+1, `op_k` is an ordered choice of the infix tokens with binding power bk, and `pre_k` is an ordered choice of the prefix tokens with binding power bk. In `group` and `arguments`, `level_1` replaces `or_expr`. In `op_k` and `pre_k`:

- symbol tokens come first, longest first;
- a keyword token `t` is written `'t' !id_cont`; `not in` is written `'not' S 'in' !id_cont` and comes before `in`;
- in `pre_k`, a custom keyword token is written `'t' !id_cont !'('`, so that `t(` begins a function call.

For the standard operator set, b1 to b4 are 10, 20, 30, and 40, and the derived grammar is `rules.peg`, with `or_expr`, `and_expr`, `not_expr`, `cmp_expr`, and `operand` as levels 1 to 5.

Example: registering an infix keyword operator `precedes` with binding power 40 adds `'precedes' !id_cont` to `cmp_op`. Registering a prefix symbol operator `~` with binding power 50 adds a level between `cmp_expr` and `operand`: `tilde_level <- '~' s tilde_level / operand`.

An engine's operator set, custom types, schema, and functions MUST NOT change after it parses its first expression. A host MUST reject a later registration.

Note: the corpus has no cases with custom operators yet, because it has no way to describe one. Portable operator signatures are an open issue (§15).

### 6.6 Limits

The **length** of an expression text is the number of octets in its UTF-8 encoding.

The **nesting depth** of a position in an expression text is the number of the following that contain it: groups, list literals, function call argument lists, and prefix operator applications. The nesting depth of a text is the greatest nesting depth of any position in it.

An expression validator MUST reject with `length_exceeded` an expression text longer than its maximum length, and with `depth_exceeded` one whose nesting depth exceeds its maximum depth. The default maximum length is 10,000 octets and the default maximum depth is 100. A host MAY let the deployer configure either limit to another positive value, and MUST NOT offer a way to remove them.

```
((((score > 1))))            # nesting depth 4
not not active               # nesting depth 2
f(a, [1, 2])                 # nesting depth 2 at 1 and 2
```

Rationale: the limits bound the cost of parsing untrusted text (§12). The depth is defined on the text, not on a particular parser's recursion, so that every host accepts and rejects the same texts.

## 7. Typing

This section is normative. An expression validator MUST compute a static type for every subexpression of a well-formed expression and MUST reject the expression with the error given when a rule in this section fails.

### 7.1 Static types

| Subexpression | Static type |
|---|---|
| Integer, float, string, or boolean literal | `Int`, `Float`, `Str`, or `Bool` |
| List literal | a list whose element types are the static types of its elements |
| Field reference | the type of the field path, with any `?` removed |
| Function call | the function's result type, with any `?` removed |
| Operator application | the result type of the selected operator definition (§7.3, §7.5) |

### 7.2 Compatibility

Two static types are **comparable** when both have a primitive base type and either their base types are equal or both base types are `Int` or `Float`.

A static type A is **assignable** to a declared type T when:

- T has a primitive base type, A has a primitive base type, and either base(A) = base(T) or base(A) is `Int` and base(T) is `Float`;
- T is a struct and A is the same struct;
- T is a list with element types U1…Um, A is a list, and every element type of A is assignable to some Ui. A list literal with no elements is assignable to every list type.

### 7.3 Built-in operators

| Operator | Operand rule | Result |
|---|---|---|
| `and`, `or` | both operands have base type `Bool` | `Bool` |
| `not` | the operand has base type `Bool` | `Bool` |
| `=`, `!=` | the operands are comparable | `Bool` |
| `<`, `>`, `<=`, `>=` | the operands are comparable, and their base types are not `Bool` | `Bool` |
| `in`, `not in` | the left operand has a primitive base type; the right operand is a list literal; every element is comparable with the left operand | `Bool` |
| `contains` | both operands have base type `Str` | `Bool` |

An expression validator MUST reject an application of a built-in operator whose operands break its rule with `type_mismatch`, unless an overload applies (§7.5).

Note: the right operand of `in` is limited to a list literal. Membership in a list field is an open issue (§15).

### 7.4 Function calls

A call to a function with p parameters, r of them required, MUST have at least r and at most p arguments, and each argument's static type MUST be assignable to its parameter's declared type. An expression validator MUST reject a call that breaks either rule with `type_mismatch`.

### 7.5 Overloads and custom operators

For an application of an operator token, the candidates are the enabled definitions with that token and fixity, in registration order, with the built-in definition first when the token is a built-in operator.

1. If there are no candidates, the validator MUST reject the expression with `unknown_operator`.
2. Otherwise, the selected definition is the first candidate whose input types equal the operands' static types by name; failing that, the first custom candidate to whose input types the operand types are assignable; failing that, the built-in definition if its rule in §7.3 holds.
3. If no definition is selected, the validator MUST reject the expression with `type_mismatch`.

### 7.6 Result type

The result type of an expression is the static type of its root. An expression validator MUST reject an expression whose result type is a list or a struct with `type_mismatch`. An implementation MUST report the result type of an accepted expression: a primitive type name, or a custom type name.

### 7.7 Order of checks

When an expression text breaks more than one rule, an expression validator MUST report the first error found by this procedure:

1. If the text is longer than the maximum length, `length_exceeded`.
2. Parse the text with the grammar. Let the viable prefix be the longest prefix of the text that is also a prefix of some well-formed text. If some position in the viable prefix has a nesting depth greater than the maximum depth, `depth_exceeded`. Otherwise, if the text is not well formed, `syntax`.
3. Visit the parse tree in post-order, left to right: operands before the operator applied to them, arguments before the call, earlier arguments first. Report the first of `unknown_field`, `unknown_function`, `unknown_operator`, or `type_mismatch` that a visited node breaks.
4. If the result type is a list or a struct, `type_mismatch`.

```
missing = 1 1                # syntax, not unknown_field
f(missing)                   # unknown_field, before unknown_function for f
name = 5 and missing > 1     # type_mismatch for name = 5
```

## 8. Records

This section is normative for evaluators.

### 8.1 Record model

A record is a mapping from names to values in the JSON data model (RFC 8259): null, `true`, `false`, numbers, strings, arrays, and objects. A host MAY accept its own native values in place of JSON values, under these rules: native integer and floating-point types are numbers; a native boolean is not a number; a native map with string keys is an object; a native sequence is an array.

Keys of a record or of a nested object that the schema does not declare are ignored.

### 8.2 Value conformance

A value conforms to a type when:

| Type | Conforming values |
|---|---|
| `Int` | a number with no fractional part from −2^63 to 2^63−1 |
| `Float` | a finite number |
| `Str` | a string |
| `Bool` | `true` or `false` |
| List `List[U1\|…\|Un]` | an array in which every element conforms to some Ui; a null element conforms only to an optional Ui |
| Struct `S` | an object in which every field of `S` conforms (§8.4) |
| Custom type | a value conforming to the base type, which the custom type's validator accepts |

and every constraint on the field holds (§8.3).

### 8.3 Constraint checking

Constraints are checked as §5.6 states, with values compared as §9.4 compares them. A `pattern` matches when the whole string matches the I-Regexp, per RFC 9485.

### 8.4 Field conformance

A field of a record, or of an object that is a struct value, conforms when:

- the field is required, and its value is present, not null, and conforms to its type; or
- the field is optional, and its value is absent, null, or conforms to its type.

A record conforms to a schema when every top-level field conforms.

### 8.5 Validation modes

An evaluator MUST validate each record against the schema before evaluating expressions against it, in one of two modes, chosen when the engine is created:

- **strict**: for a record that does not conform, the evaluator MUST report `decision_validation` and MUST NOT evaluate expressions against that record.
- **loose**: the evaluator MUST treat as missing each smallest non-conforming field path, MUST report a warning naming each such path, and MUST then evaluate expressions against the record.

In loose mode, the smallest non-conforming field path is the field path of the innermost field that does not conform: a non-conforming field of a struct value makes only that field missing, not the struct or its other fields. A list with a non-conforming element makes the whole list field missing.

The default mode is host-defined. Eval cases in the corpus run in loose mode.

Values are never converted between types. The string `'600'` does not conform to `Int`.

Note: the code `decision_validation` keeps the Python host's word for a record.

## 9. Evaluation

This section is normative for evaluators and, through §10.1, for SQL targets.

### 9.1 Values and unknown

Every subexpression of an expression evaluates, for a given record, to either a value of its static type or to **unknown**. For a subexpression of type `Bool`, the possible results are true, false, and unknown.

### 9.2 Field references

A field reference evaluates to the value at its field path in the validated record. It evaluates to unknown when the path is missing: when the record has no value at the path or at any prefix of it, when the value there or at any prefix is null, or when record validation made the path missing (§8.5).

### 9.3 Logical operators

`not`, `and`, and `or` follow three-valued logic:

| a | b | `not a` | `a and b` | `a or b` |
|---|---|---|---|---|
| true | true | false | true | true |
| true | false | false | false | true |
| true | unknown | false | unknown | true |
| false | true | true | false | true |
| false | false | true | false | false |
| false | unknown | true | false | unknown |
| unknown | true | unknown | unknown | true |
| unknown | false | unknown | false | unknown |
| unknown | unknown | unknown | unknown | unknown |

### 9.4 Comparison, membership, and containment

If either operand of `=`, `!=`, `<`, `>`, `<=`, `>=`, or `contains` is unknown, the result is unknown. Otherwise:

- Numbers compare by exact mathematical value. An `Int` and a `Float` are compared without rounding either.
- Strings are equal when they are the same sequence of scalar values. `<`, `>`, `<=`, and `>=` order strings lexicographically by scalar value. Comparison is case-sensitive and does not depend on locale or collation.
- Booleans are equal when both are true or both are false.
- A value of a custom type compares as a value of its base type.
- `a != b` is `not (a = b)`.
- `a contains b` is true when the scalar values of `b` occur contiguously in `a`, and false otherwise. Every string contains the empty string.

`x in [e1, …, en]` has the value of `x = e1 or … or x = en` under §9.3; with no elements it is false, for every `x` including unknown. `x not in L` has the value of `not (x in L)`; with no elements it is true, for every `x`.

### 9.5 Function calls

An evaluator evaluates a function call as follows:

1. Evaluate the arguments.
2. If an argument is unknown and its parameter is required, the call is unknown, and the evaluator MUST NOT invoke the implementation.
3. Otherwise, invoke the implementation with the argument values, passing null for each optional parameter whose argument is unknown or omitted.
4. If the implementation returns null and the result type is optional, the call is unknown. If it returns a value that conforms to the result type (§8.2, without constraints), the call has that value.
5. Otherwise the call is an evaluation error: when the implementation fails, when the engine has no implementation for the function, when it returns null for a required result type, or when it returns a non-conforming value.

### 9.6 Custom operators

An application of a custom operator is unknown when any operand is unknown, and the evaluator MUST NOT invoke the implementation in that case. Otherwise the evaluator invokes the implementation with the operand values; a failure, or a result that does not conform to the result type, is an evaluation error.

### 9.7 Evaluation errors

A subexpression that is an evaluation error has the result unknown for the rest of evaluation. An evaluation error MUST NOT stop the evaluation of other expressions or other records.

Note: how an evaluator reports evaluation errors to its caller is an open issue (§15). Under this section an evaluation error can never make an expression match, but it can make an expression fail to match.

### 9.8 Matching

An expression whose result type is `Bool` **matches** a record when it evaluates to true for that record. An expression that evaluates to false or unknown does not match.

An expression with another result type evaluates to a value or to unknown. How a host uses that value, for example in a score, is outside this specification.

### 9.9 Evaluation order

An evaluator MAY evaluate operands in any order, and MAY skip an operand that cannot change the result under §9.3. Function and custom operator implementations SHOULD be deterministic and free of side effects, because an evaluator MAY invoke them any number of times, including not at all.

Note: §9.3 gives the same result whichever operand is evaluated first or skipped, so the order is not observable in the result.

## 10. SQL targets

This section is normative for SQL targets.

### 10.1 Required equivalence

For every engine, every expression E with result type `Bool` that a SQL target compiles, and every table whose rows each correspond to a conforming record, the rows the compiled predicate selects MUST be exactly the rows whose records E matches (§9.8). A row corresponds to a record when each field path maps to a column, a missing value is SQL NULL, and every other value is the column's value.

This requirement does not cover rows that correspond to non-conforming records, since a SQL target does not validate rows. A database's own constraints are the equivalent of record validation there.

### 10.2 Construction

A SQL target MUST build the predicate only from:

1. identifiers for field paths, quoted by the dialect's identifier quoting, or column expressions the developer mapped to a field path;
2. operator and keyword text from the target's own fixed table;
3. the names of functions declared in the schema;
4. placeholders for parameters.

Every literal in the expression MUST become a bound parameter, or part of one. A SQL target MUST NOT place expression text in the predicate by any other route.

### 10.3 Rendering

A SQL target MUST render each construct so that §10.1 holds. In particular:

- SQL's three-valued logic over NULL gives the results of §9.3 and §9.4 when missing values are NULL; a target MUST NOT add tests that change those results.
- String ordering MUST be by scalar value, for example with a binary or `C` collation, whatever the column's default collation.
- `x in []` MUST select no rows and `x not in []` MUST select every row.
- `contains` with an empty right operand MUST be true for every non-NULL left operand.
- Comparisons between `Int` and `Float` values MUST be exact.

### 10.4 Unsupported constructs

A SQL target MUST raise `unsupported` rather than produce an approximation when it cannot satisfy §10.1 for an expression, including for: a field path with no column; a custom operator for which the target has no rendering; a function it cannot emit; a list literal anywhere other than the right operand of `in` or `not in`; and an expression whose result type is not `Bool`.

A function call is emitted by name, and the database function MUST behave as the developer's in-process implementation does, including for NULL arguments. That equivalence is the developer's responsibility; a target cannot check it.

## 11. Error codes

This section is normative. Every error an implementation reports for schema text, expression text, a record, or a compilation MUST carry one of these codes as a string that a caller can read. Messages are not normative.

| Code | Reported by | When | Section |
|---|---|---|---|
| `schema_parse` | schema processor | Schema text does not match `schema`, or a literal in it is out of range | §4, §5 |
| `schema_validation` | schema processor | A parsed schema breaks a rule of §5.8 | §5.6–§5.8 |
| `syntax` | expression validator | Expression text does not match the grammar, or a literal in it is out of range | §4, §6.1 |
| `length_exceeded` | expression validator | The text is longer than the maximum length | §6.6 |
| `depth_exceeded` | expression validator | The nesting depth exceeds the maximum depth | §6.6 |
| `unknown_field` | expression validator | A field reference is not a field path of the schema | §6.2 |
| `unknown_function` | expression validator | A call names an undeclared function | §6.2 |
| `unknown_operator` | expression validator | An operator token has no enabled definition | §6.4, §7.5 |
| `type_mismatch` | expression validator | An operand, argument, or result type breaks §7 | §7 |
| `decision_validation` | evaluator | A record does not conform, in strict mode | §8.5 |
| `evaluation` | evaluator | An evaluation error occurred | §9.7 |
| `unsupported` | SQL target | The target cannot compile the expression equivalently | §10.4 |
| `operator_conflict` | any host | A custom operator registration breaks §6.5 | §6.5 |

The list is closed: a new code is added only by changing this document. A host MAY define further codes for errors in its own API, such as an invalid option, that are not about schema text, expression text, records, or compilation.

## 12. Security considerations

[`docs/security.md`](../docs/security.md) states the threat model: an attacker controls the full text of expressions, and the developer controls the schema, registrations, column mappings, and process. The requirements of this document that carry the guarantees there are:

- **The schema is an allowlist.** §6.2 and §7.5 reject every field, function, and operator the engine does not declare.
- **User text never executes.** §10.2 makes every literal a parameter; §9 gives literals no other role.
- **Emitted SQL comes from the developer or is a parameter.** §10.2 lists the only four sources.
- **Only registered callables run.** §9.5 and §9.6 invoke only declared functions and registered operators.
- **Cost is bounded.** The language has no loops, recursion, or definitions; §6.6 bounds length and depth. Evaluation is linear in the expression's length, plus the cost of developer functions.
- **One meaning on every target.** §9 and §10.1.

A `pattern` constraint is an I-Regexp (§5.6), which can be matched in time linear in the input; an implementation SHOULD use a linear-time matcher, because records often come from untrusted users.

Schemas are trusted. An implementation that accepts schemas from untrusted parties SHOULD bound schema size, struct nesting, and the number of field paths, because §5.9 can produce a number of paths exponential in the length of the schema text.

A browser-side expression validator is a convenience for users. A server MUST validate every expression it receives itself, and only the server's result decides whether the expression runs.

## 13. Worked example

Appendix A applies this specification to one schema, one expression, and four records.

## 14. Current state of implementations

This section is non-normative. It summarizes where the hosts disagree with this specification as of 2026-12-06. The authoritative list is the `xfail` map on each corpus case, which names each host that fails the case and why.

| Area | Python | Go | TypeScript |
|---|---|---|---|
| Truncated input (§6.1) | `IndexError` instead of a `syntax` error | conforms | conforms |
| Undeclared functions (§6.2) | accepted | conforms | conforms |
| Built-in operator types (§7.3) | not checked | accepts `=` between lists; checks only the first list element | same as Go |
| Function arity and argument types (§7.4) | not checked | conforms | conforms |
| List or struct result (§7.6) | accepted | accepted | accepted |
| Integer range (§4.4) | any size accepted | conforms | rounded to a JavaScript number |
| Limits (§6.6) | none | depth counted by parser recursion; length reported as `syntax` | same as Go |
| `not` before a name starting with `in`, as in `not internal` (§6.3) | syntax error | syntax error | syntax error |
| Whitespace and commas (§4.4, §6.2) | accepts `lower (x)`, `a . b`, `['a' 'b']` | same | same |
| Prefix operator as a comparison operand (§6.3) | accepted | accepted | accepted |
| Reserved word as an operand (§4.3) | cannot be checked | reported as `unknown_field` | same as Go |
| Error order (§7.7) | cannot be checked | reports `unknown_field` before a later syntax error | same as Go |
| Missing values (§9) | errors turned into false by `and` and `or`, so `not` can match; `x not in []` false for missing `x` | same | same |
| Record validation (§8) | custom type validators not run; struct fields not validated | struct fields not validated | struct fields not validated |
| String order (§9.4) | conforms | conforms | UTF-16 code unit order |
| Schema grammar (§5) | type names only inside `List[...]`, no space before `\|`; no `?` on parameters or results; no list results; several declarations per line; optional commas in constraints; reserved words accepted as names | same, except `?` on parameters and results works | same as Go |
| Schema validation (§5.6, §5.8) | constraint keys, kinds, and patterns unchecked; cycles through lists and structs named like primitives accepted | same, and optional parameter order unchecked | same as Go |
| Error codes (§11) | error classes only, so the corpus runner maps each code to a class and cannot tell `syntax` from `unknown_field` | conforms | conforms |
| SQL targets (§10) | column collation, not code point order; Postgres `contains` binds its parameters in the wrong order; ClickHouse takes a list's type from its first element | not run against databases | no SQL targets |

## 15. Open issues

Each entry is a language change that real use has asked for and that this specification does not yet define. Each is decided here, in this document, before any host implements it. Sources: the playground findings at amino-playground commit `32d39b3` (`docs/amino-findings.md`, friction log entries F1–F30), and the ADRs.

| # | Issue | What was wanted | Source |
|---|---|---|---|
| 1 | Presence test | `assignee is missing`, `grew_job is missing`; today `assignee = ''` | findings: issue routing, audience, budget, access policy; F3, F13, F30 |
| 2 | Membership in a list field | `'bug' in labels`, `workflow in counted_workflows`, with renderings for every SQL target | findings: issue routing, events, audience; F6, F26 |
| 3 | Dates, times, and durations | `pushed_at > now - 28d`, `p50_last10 > 10m`, comparisons that respect time zones | findings: six domains; F16, F24 |
| 4 | Request inputs | `doc.owner_id = <current user>`, `days_between(pushed_at, <today>) < 28`, thresholds and a flag key, each supplied per request and bound as a SQL parameter instead of read from the record | findings: six domains; F11, F21, F29 |
| 5 | Visible evaluation errors | an explain or trace result, structured error positions, and errors reported per record instead of only counting as unknown (§9.7) | findings: evaluation and diagnostics; F13, F18, F20 |
| 6 | Failing closed and an explicit otherwise | `target: otherwise` as the last rule, where a catch-all `true` graded a record with no median as on target; a hold or deny rule whose evaluation fails counting as matched | F28; findings: deploy holds, access policy |
| 7 | Aggregates | `percentile(signal_s, 90) <= 5m over runs where branch = default_branch in last 28d`; `count(signal_s > warn_s) / count() <= 0.1`, as SQL has `percentile_cont` and `count(*) filter (where ...)` | F23; findings: CI budget |
| 8 | Arithmetic and unary minus | `signal_s > warn_s * 2`; `-amount > 500` | F17, F25 |
| 9 | Outcomes separate from rule ids | `warn when slow` and `warn when burning` as two rules giving one level, with a flag such as `burning` beside the level | F27 |
| 10 | Access to the previous verdict | "stay urgent until the median is under 9 minutes", so a level needs a margin to change and does not flap at a line | findings: CI budget |
| 11 | Expected outcomes carried with rules | each rule set lists sample records and the verdict each should get, checked mechanically | findings: "a way to say what a rule should decide" |
| 12 | String escapes | `title = ` followed by a literal for Women's Tech Breakfast, or `merchant = ` one for Joe's Coffee | ADR 005; F8 |
| 13 | Case-insensitive comparison | a case-insensitive `=` or `contains` that every target renders the same way | findings: issue routing, budget |
| 14 | Named, reusable conditions | `not_this_edition` defined once and used by several rules and a saved query | F15; findings: events, deploy holds |
| 15 | Line breaks in expressions | a long expression written across lines | findings: the language |
| 16 | Portable operator signatures and SQL renderings | a schema text form for custom operators such as `has`, carried by schema export, with per-dialect renderings | ADR 005 consequence 4; findings: extending Amino |
| 17 | Schema export in JSON | a JSON form of the schema including operator signatures | ADR 002 decision 5; ADR 005 consequence 4 |

## 16. References

### 16.1 Normative references

- Bradner, S., "Key words for use in RFCs to Indicate Requirement Levels", RFC 2119.
- Leiba, B., "Ambiguity of Uppercase vs Lowercase in RFC 2119 Key Words", RFC 8174.
- Ford, B., "Parsing Expression Grammars: A Recognition-Based Syntactic Foundation", POPL 2004.
- Bray, T., "The JavaScript Object Notation (JSON) Data Interchange Format", RFC 8259.
- Bormann, C. and Bray, T., "I-Regexp: An Interoperable Regular Expression Format", RFC 9485.
- Berners-Lee, T., Fielding, R., and Masinter, L., "Uniform Resource Identifier (URI): Generic Syntax", RFC 3986.
- Davis, K., Peabody, B., and Leach, P., "Universally Unique IDentifiers (UUIDs)", RFC 9562.
- IEEE, "IEEE Standard for Floating-Point Arithmetic", IEEE 754-2019.
- The Unicode Consortium, "The Unicode Standard", for scalar values and the `White_Space` property.

### 16.2 Informative references

- [`docs/security.md`](../docs/security.md): threat model and guarantees.
- [`docs/schema-language.md`](../docs/schema-language.md) and [`docs/expression-language.md`](../docs/expression-language.md): guides to the two languages.
- [`docs/targets.md`](../docs/targets.md): the targets that ship with the hosts.
- ADRs 002, 003, 004, 005, 006, and 007 in [`docs/adr/`](../docs/adr/).
- `pe`, the PEG library the grammar check uses: <https://github.com/goodmami/pe>.

## Appendix A. Worked example

This appendix is non-normative.

Schema text:

```
id: Int
score: Int?
state_code: Str {exactLength: 2}
struct Meta { tier: Int {min: 1} }
meta: Meta
```

Expression text:

```
not (score < 600 and state_code in ['CA', 'NY']) or meta.tier >= 2
```

The expression is well formed under `rules.peg`. Its parse groups `not` over the parenthesized `and`, and `or` at the top. Typing: `score < 600` compares `Int` with `Int`; `state_code in ['CA', 'NY']` has a `Str` left operand and a list literal of `Str`; `meta.tier >= 2` compares `Int` with `Int`; `not`, `and`, and `or` have `Bool` operands. The result type is `Bool`. Its nesting depth is 3: the list elements are inside the `not` application, the group, and the list.

Records, evaluated in loose mode:

| id | Record | Validation | `score < 600 and state_code in [...]` | `meta.tier >= 2` | Result | Matches |
|---|---|---|---|---|---|---|
| 1 | `{"id": 1, "score": 580, "state_code": "CA", "meta": {"tier": 1}}` | conforms | true | false | false or false | no |
| 2 | `{"id": 2, "score": 700, "state_code": "CA", "meta": {"tier": 1}}` | conforms | false | false | true or false | yes |
| 3 | `{"id": 3, "state_code": "CA", "meta": {"tier": 1}}` | conforms; `score` is optional and absent | unknown | false | unknown or false | no |
| 4 | `{"id": 4, "score": 580, "state_code": "California", "meta": {"tier": 0}}` | `state_code` breaks `exactLength`; `meta.tier` breaks `min`; both missing | unknown | unknown | unknown or unknown | no |

What does not appear: record 4's `meta` struct is not made missing as a whole, only `meta.tier` (§8.5); and no function is called, so no evaluation error can occur. A SQL target compiling this expression with `score` as a nullable column selects exactly row 2.
