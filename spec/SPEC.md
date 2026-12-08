# Amino Language Specification

**Status**: Draft
**Version**: 0.2
**Date**: 2026-12-08
**Decision record**: [ADR 007](../docs/adr/007-the-specification-is-normative.md)

This document specifies Amino language version 0.2: the schema language, the expression language, how expressions are typed and evaluated against records, and what a SQL target must preserve. It is normative for every implementation, including any reference implementation. Its audience is people implementing Amino and people reviewing changes to the language.

The specification consists of this document, the grammars [`grammar/schema.peg`](grammar/schema.peg) and [`grammar/rules.peg`](grammar/rules.peg), and the conformance corpus in [`conformance/`](conformance/README.md).

**Contents**: [1 Introduction](#1-introduction) · [2 Conventions](#2-conventions) · [3 Conformance](#3-conformance) · [4 Lexical rules](#4-lexical-rules) · [5 Schema language](#5-schema-language) · [6 Expression language](#6-expression-language) · [7 Typing](#7-typing) · [8 Records](#8-records) · [9 Evaluation](#9-evaluation) · [10 SQL targets](#10-sql-targets) · [11 Error codes](#11-error-codes) · [12 Security considerations](#12-security-considerations) · [13 Worked example](#13-worked-example) · [14 Current state of implementations](#14-current-state-of-implementations) · [15 Open issues](#15-open-issues) · [16 References](#16-references)

## 1. Introduction

Amino is a small expression language for conditions over records. A developer writes a **schema** that declares the fields, structs, types, and functions available. Users write **expressions** against that schema. An implementation checks each expression against the schema, then either evaluates it against records in process or compiles it for a database.

| Component | What it is | Defined in |
|---|---|---|
| Schema language | The text that declares fields, structs, constraints, and functions | [§5](#5-schema-language), `grammar/schema.peg` |
| Expression language | The text of one expression, written against a schema | [§6](#6-expression-language), `grammar/rules.peg` |
| Typing | The static rules that accept or reject an expression before it runs | [§7](#7-typing) |
| Records | The data an expression is applied to, and when a record conforms to a schema | [§8](#8-records) |
| Evaluation | The outcome of an expression for one record, including missing values and errors | [§9](#9-evaluation) |
| SQL targets | What a translation to SQL must preserve | [§10](#10-sql-targets) |
| Error codes | The names every implementation reports for each kind of rejection | [§11](#11-error-codes) |

## 2. Conventions

### 2.1 Requirement keywords

The key words MUST, MUST NOT, REQUIRED, SHOULD, SHOULD NOT, RECOMMENDED, MAY, and OPTIONAL are to be interpreted as described in RFC 2119 and RFC 8174 when, and only when, they appear in all capitals.

### 2.2 Normative and non-normative content

Sections 2 to 12, including their tables, §16.1, and the two grammar files are normative. Within them, code blocks of examples and paragraphs labelled "Example:", "Note:", or "Rationale:" are non-normative. Sections 1, 13, 14, 15, and 16.2 are non-normative.

Where the grammar and the prose of this document disagree about what text is syntactically well formed, the grammar governs. Prose governs everything else: typing, evaluation, limits, and error codes.

### 2.3 Grammar notation

The grammars are parsing expression grammars (PEG) in the notation of Ford (2004):

| Notation | Meaning |
|---|---|
| `a <- e` | rule `a` is defined as expression `e` |
| `'x'`, `"x"` | the literal characters `x`, compared case-sensitively |
| `[a-z]` | one character in the class |
| `\t`, `\n`, `\r`, `\uXXXX`, `\UXXXXXXXX` | escapes, in literals and classes, for tab, line feed, carriage return, and the character with that hexadecimal code point |
| `.` | any one character |
| `e1 e2` | sequence |
| `e1 / e2` | ordered choice: `e2` is tried only if `e1` fails |
| `e*`, `e+`, `e?` | zero or more, one or more, optional; all are greedy and do not backtrack |
| `!e`, `&e` | negative and positive lookahead; consume nothing |
| `#` | a comment to the end of the line |

A text is well formed when the first rule of the grammar matches the entire text. Characters are Unicode scalar values. The first rule of `schema.peg` is `schema`; the first rule of `rules.peg` is `expression`. A rule defined in both files has the same definition in both.

Note: PEG is unambiguous by construction, so each well-formed text has exactly one parse. The precedence and associativity in §6.3 are those of that parse.

### 2.4 Terminology

- **developer**: the party that writes the schema, registers custom types, operators, and functions, and configures targets. Trusted.
- **user**: the party that writes expressions. Not trusted.
- **deployer**: the party that runs an implementation and sets its limits and modes. Usually the developer.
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
- **missing**: said of a field path whose value in a record is absent, null, or removed by record validation (§8.5), and of a function call that has no value for that reason (§9.5).
- **evaluation error**: a failure inside a function or custom operator implementation, a value that does not conform to the type it is passed as or returned as, or a call to a function the engine has no implementation for (§9.5, §9.6).
- **outcome**: the result of evaluating a subexpression for one record: a value, **unknown** (a value it needs is missing), or **error** (an evaluation error decided it). For type `Bool`, the outcomes are true, false, unknown, and error (§9.1).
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

A requirement addressed to "a host" in this document, such as a rule for registering a custom type or operator, belongs to the expression validator role.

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
- parse cases: expression text that is accepted with a result type, or rejected with an error code, against a schema and an operator set that may include custom operators;
- eval cases: records and expressions, with the ids of the records whose outcome is true, unknown, or error; or an expression for which matching must be rejected, with its error code.

An implementation MUST run every corpus case for its roles and MUST report a case as failing when its result differs from the case. A SQL target runs the eval cases over the conforming records of each file (§10.5).

Every reject case states, in its `grammar` field, whether the text is well formed. A reject case whose text is well formed is **semantic**: a rule outside the grammar rejects it, such as an unknown field (§6.2), a type mismatch (§7), or an out-of-range literal (§4.4). A limit (§6.6) can reject a text either way.

`scripts/check_grammar.py` checks the corpus against the grammars with a pinned PEG library. It requires that:

1. every corpus file and case has the fields the corpus format defines, with known values;
2. every accepted text, every schema text of a parse or eval file, and every expression text of an eval case is well formed;
3. a reject case's text is well formed exactly when its `grammar` field says `accept`;
4. a reject case with `unknown_field`, `unknown_function`, `unknown_operator`, `type_mismatch`, or `schema_validation` has `"grammar": "accept"`;
5. text that is not a sequence of Unicode scalar values is never well formed;
6. the grammar §6.5 derives for the standard operator set is `rules.peg`, and each parse file that declares custom operators is checked against the grammar derived for its operator set;
7. rules defined in both grammar files have identical definitions.

### 3.4 Disagreements

When an implementation and this specification disagree, the implementation is wrong or the specification has a gap. Neither the implementation nor any reference implementation decides which.

This subsection and §3.5 state the project's change process. They bind contributors to this repository, not implementations. A disagreement is resolved in this order:

1. If the specification is silent or ambiguous, the specification is changed first, in a pull request that also adds or changes corpus cases.
2. Otherwise the corpus case stands, and the implementation records an expected failure for that case, with a reason, using the case's `xfail` map.
3. The implementation is fixed and removes its marker.

A corpus case is not changed to match an implementation unless this specification changes in the same pull request.

### 3.5 Versions and changes

This document specifies Amino language version 0.2. Version 0.2 changes version 0.1 in these ways, recorded as rules R24 to R29 of ADR 007:

- §5.11 sets exact limits on `pattern` constraints. A schema processor now rejects patterns that version 0.1 required it to accept, such as `(a{100}){100}`.
- §6.7 accepts a presence test whose operand is a field reference or function call in parentheses.
- §9.8 says that an expression whose result type is a custom type based on `Bool` cannot match.
- §4.4 and §8.2 give `Float` one zero, positive zero, so a function or operator never receives or returns negative zero (§9.5, §9.6).
- §6.6 lets a host refuse configured limits above the largest it supports.

Until version 1.0, any change may change which texts are accepted or what they mean; each such change increments the minor version. From 1.0, a change that makes previously accepted text rejected, or changes its meaning, increments the major version.

A change to the language lands in this order: this document; the grammars, if the syntax changes; the corpus, with cases that fail on the old behavior and `xfail` markers for each host that does not have the new behavior yet; then each host.

An implementation MUST be able to report the language version it implements.

### 3.6 Reference implementations

A reference implementation is a host that the project keeps complete and current as a working example. The Rust core in `rust/` is the reference implementation; see [ADR 008](../docs/adr/008-the-rust-core-is-the-reference-implementation.md). Python was the reference implementation in version 0.1.

A reference implementation MUST conform to this specification and has no authority to decide behavior. Where it disagrees with this specification, §3.4 applies to it as to any other host.

### 3.7 Out of scope

- **Host APIs.** Function names, option names, and how results are returned are each host's own. This document constrains what those APIs accept and compute, not how they are called.
- **Rule sets and match modes.** Hosts evaluate several expressions together with modes such as `all`, `first`, `inverse`, and `score`. This document defines the outcome of one expression for one record (§9.8); how a rule set combines outcomes is not yet specified, and hosts differ until it is (§15).
- **Column mapping.** How a SQL target maps field paths to columns is target configuration (§10.4).
- **Custom type validators and function implementations.** These are developer code. This document defines when they are invoked and what their results mean (§5.7, §9.5).
- **Trust in schemas.** Schemas, column mappings, and registrations come from the developer and are trusted (§12).
- **Sequencing, mutation, projection, ordering, and aggregation.** Amino says which records qualify. [ADR 005](../docs/adr/005-one-language-for-user-written-conditions.md) lists these as non-goals. §15 records a request for aggregates, which needs a new ADR before it can be designed.

## 4. Lexical rules

This section is normative.

### 4.1 Text

Schema text and expression text are sequences of Unicode scalar values. An implementation that receives either as bytes MUST decode them as UTF-8. It MUST reject bytes that are not valid UTF-8, and a host string that is not a sequence of scalar values, such as one holding an unpaired surrogate, with `schema_parse` or `syntax` respectively.

### 4.2 Whitespace and line terminators

Whitespace is the space (U+0020) and the horizontal tab (U+0009). Whitespace MAY appear between tokens wherever the grammars allow it, and has no meaning beyond separating tokens.

Expression text MUST NOT contain a line terminator. Schema text uses line terminators CR LF, LF, and CR to separate lines.

### 4.3 Names and reserved words

A name is an ASCII letter or `_`, followed by ASCII letters, digits, and `_` (rule `name`). Names are case-sensitive.

These are reserved words in both languages, under every operator preset:

- `and`, `contains`, `false`, `in`, `not`, `or`, and `true`, in any mix of upper and lower case;
- `struct` and `List`, exactly as written.

A name that is a reserved word is not an `identifier`. A schema MUST NOT use a reserved word as the name of a field, struct, parameter, or function; a schema processor MUST reject such a schema with `schema_parse`. An expression validator MUST reject a reserved word used as a field reference or function name with `syntax`.

The operators and literals themselves are lowercase: `AND` is reserved, so it can name nothing, but it is not the operator `and`, and `TRUE` is not a literal.

`is` and `missing` are not reserved. They act as keywords only after an operand, in a presence test (§6.7).

Rationale: reserving every letter case of the keywords leaves room to accept `AND` as an operator later without breaking a schema that uses it as a name.

### 4.4 Literals

The same literal forms are used in expressions and in schema constraint values.

| Literal | Grammar rule | Type | Value |
|---|---|---|---|
| Integer | `integer` | `Int` | The decimal integer written, with an optional leading `-`. Leading zeros are permitted and do not change the value. |
| Float | `float` | `Float` | The IEEE 754 binary64 value nearest to the decimal number written, rounding ties to even. `-0.0` is positive zero. |
| String | `string` | `Str` | The scalar values between the single quotes. |
| Boolean | `boolean` | `Bool` | `true` or `false`. |
| List | `list` | list of its element types | The elements in order. Elements are literals, including lists. |

An integer literal MUST denote a value from −2^63 to 2^63−1. A float literal MUST round to a finite value. An expression validator MUST reject a literal outside these ranges with `syntax`, at the point §7.7 gives; a schema processor MUST reject one with `schema_parse`.

A number literal is not followed directly by a letter, digit, or `_`: `1and`, `10m`, and `1e3` are not literals. A float literal has digits on both sides of the `.`: `.5` and `5.` are not literals.

A string literal cannot contain `'`, or a control character other than the tab. The excluded control characters are those in the Unicode general category Cc other than U+0009: U+0000 to U+0008, U+000A to U+001F, and U+007F to U+009F. There is no escape mechanism.

Note: string escapes are an open issue (§15). Doubling the quote, as in `'it''s'`, could be added without changing any text accepted today. A backslash escape could not, since `\` is an ordinary character in strings and in `pattern` constraints.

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
note: Str?
contact: email                 # email is a built-in custom type (§5.7)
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

`Date`, `Time`, `DateTime`, and `Duration` are reserved type names for a future version (§15). A schema MUST NOT declare a struct with one of these names or use one as a type, and a host MUST NOT register a custom type with one.

A trailing `?` marks a type optional:

| Where | Meaning |
|---|---|
| A field's type | The field MAY be absent or null in a record. |
| A list element type | An element MAY be null. |
| A parameter's type | The argument MAY be omitted, or MAY be missing (§9.5). |
| A function's result type | The function MAY return null, which makes the call missing (§9.5). |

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
| `pattern` | `Str` | `Str`, an I-Regexp (RFC 9485) within the limits of §5.11 | the whole value matches the pattern |
| `oneOf` | any primitive base | list of literals of the field's base type | value equals one element |
| `const` | any primitive base | literal of the field's base type | value equals the constraint |
| `minItems` | list | non-negative `Int` | element count ≥ constraint |
| `maxItems` | list | non-negative `Int` | element count ≤ constraint |
| `unique` | list | `Bool` | when `true`, no two elements are equal |

Length is the number of Unicode scalar values. "Number" means an integer or float literal. For a `Float` field, an integer literal in `min`, `max`, `exclusiveMin`, `exclusiveMax`, `oneOf`, or `const` stands for the same number, so `oneOf: [1, 2.5]` is valid for a `Float` field; an `Int` field accepts only integer literals in `oneOf` and `const`.

`oneOf`, `const`, and `unique` compare values by **data equality**: two values are equal when both are null; when both are numbers with the same mathematical value; when both are strings of the same scalar values; when both are booleans with the same value; when both are lists of the same length whose elements are pairwise equal; or when both are struct values whose declared fields are pairwise equal, with an absent field equal to null and undeclared keys ignored. Values of different kinds are never equal, so `true` does not equal `1`.

A schema processor MUST reject with `schema_validation`: an unknown key; a key used with a field whose type it does not apply to; a value of the wrong kind; a `pattern` that is not a valid I-Regexp; a key repeated in one block; and a constraint block on a struct-typed field.

### 5.7 Custom types

A custom type is registered with an engine through the host API. It has a name, a base type that is one of the primitive types, and a validator that accepts or rejects a value of the base type. A host MUST reject the registration of a custom type whose name is not a name, is a reserved word, a primitive type name, or a reserved type name (§5.3), or is already a custom type of the engine. The error code for that rejection is host-defined (§11).

A schema is validated against a fixed set of custom types: the built-in ones and any the host has registered for the engine. A schema processor MUST NOT report a schema as valid before that set is fixed.

Example: a host that takes custom types when an engine is created validates the schema then. A host that lets custom types be registered after the schema text is supplied completes validation when registration closes, before the engine parses its first expression.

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
4. A struct is named like a primitive type, a reserved type name (§5.3), or a registered custom type.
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

### 5.11 Implementation limits

A schema processor MAY bound how deeply `List[...]` types nest, and how deeply list literals nest in constraint values, but MUST accept at least 32 levels of each; beyond its bound it MUST reject the schema with `schema_parse`.

Every schema processor accepts and rejects the same `pattern` constraints, whatever regular expression engine it matches with. A schema processor MUST reject with `schema_validation` a schema with a `pattern` that breaks any of these limits, and MUST accept every I-Regexp that breaks none of them:

1. Every number in a range quantifier is at most 1,000.
2. Groups nest at most 32 deep.
3. On every path from the whole pattern down through nested pieces, the product of the counts of the range quantifiers is at most 1,000. The count of `{n,m}` is m, and the count of `{n}` and `{n,}` is n; a count of 0 is left out of the product, and `?`, `*`, and `+` have no count.
4. The **cost** of the pattern is at most 10,000.

The cost of a pattern is computed on its I-Regexp syntax (RFC 9485 §3):

- The cost of an `i-regexp` is the sum of the costs of its branches, and the cost of a branch is the sum of the costs of its pieces. An empty branch costs 0.
- The cost of a piece is the cost of its atom multiplied by the number of copies its quantifier asks for: 1 with no quantifier, `?`, or `*`; 2 with `+`; n with `{n}`; n + 1 with `{n,}`; and m with `{n,m}`.
- The cost of an atom is: for a group, `(` `i-regexp` `)`, the cost of its `i-regexp`; for `.`, 2; for a category escape, `\p{…}` or `\P{…}`, 100; for a character class expression, `[…]`, 2, plus 100 for each category escape in it and 1 for each of its other items: a character or single-character escape, a range such as `a-z` (1 for the whole range), and a `-` at the start or end that stands for itself. The `^` of a negated class adds nothing. So `[ab]` costs 4, `[^a-z]` costs 3, and `[\p{L}\-]` costs 103. For any other atom, the cost is 1.

Numbers are compared by their value, so `a{0001000}` is within limit 1 and `a{99999999999999999999}` is not. A range quantifier `{n,m}` whose m is less than its n, such as `a{2,1}`, is not a valid I-Regexp, as in XSD, so §5.6 rejects it before any limit applies.

```
code: Str {pattern: 'a{1001}'}                         # schema_validation: a bound over 1,000
code: Str {pattern: '(a{10}){100}'}                    # product 1,000, cost 1,000: accepted
code: Str {pattern: '(a{100}){100}'}                   # product 10,000: schema_validation
code: Str {pattern: '((a{100}){0}){11}'}               # product 1,100, leaving out the 0: schema_validation
code: Str {pattern: '\p{Lu}{100}'}                     # cost 10,000: accepted
code: Str {pattern: '[ab]{1000}[ab]{1000}[ab]{500}'}   # cost 4 × 2,500 = 10,000: accepted
code: Str {pattern: '(\p{L}{50})+a'}                   # cost 10,001: schema_validation
```

Rationale: a recursive parser and a regular expression engine both need a bound on their input's structure. Stating a minimum keeps the bound from deciding which schemas are portable. Regular expression engines bound what they compile in different ways: RE2 and Go refuse nested repetition whose counts multiply past 1,000, and the Rust `regex` crate refuses an automaton past a size limit, such as `\p{L}{1000}`, that a backtracking engine compiles. Limits computed from the pattern's text, which each of those engines meets, make every implementation accept and reject the same patterns. RFC 9485 §8 allows limits on both the range and the composition of quantifiers, which are limits 1 and 3. Limits 2 and 4 also reject patterns with no range quantifier, such as 10,001 literal characters, so they make the patterns Amino accepts a profile of I-Regexp. Rule 3 is RE2's; Go's own check is weaker only in that it skips what lies under a count of 0.

Note: the cost charges a class 100 for each category escape, so it rejects some ordinary patterns, such as `[\p{L}\p{N}]{1,50}` (cost 10,100). Write such a pattern with `+` and bound the length with `maxLength`: `{pattern: '[\p{L}\p{N}]+', maxLength: 50}`. A later version may charge such classes less, which would not change any text accepted today.

## 6. Expression language

This section is normative.

### 6.1 Structure

An expression computes one value from one record. It is a condition when its type is `Bool`. Expression text MUST match `expression` in the grammar of the engine's operator set: `rules.peg` when the engine has no custom operators, or the grammar derived by §6.5 when it has. An expression validator MUST reject text that does not match with `syntax`, subject to the order in §7.7.

Leading and trailing whitespace is permitted. An empty expression is a syntax error.

### 6.2 Operands

| Operand | Grammar rule | Requirement |
|---|---|---|
| Field reference | `field` | MUST be a field path of the schema (§5.9); otherwise the validator MUST reject the expression with `unknown_field`. |
| Literal | `literal` | §4.4 |
| Function call | `call` | MUST name a function declared in the schema; otherwise the validator MUST reject the expression with `unknown_function`. Arguments are full expressions. |
| Group | `group` | A parenthesized expression; parentheses change only grouping. |

The language has no built-in functions. Every function an expression calls is declared in the schema.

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
| 30 | `not` | prefix | — |
| 40 | `=`, `!=`, `<`, `>`, `<=`, `>=`, `in`, `not in`, `contains` | infix | none |
| 40 | `is missing`, `is not missing` | postfix | none |

A higher binding power binds tighter. `not in` is one operator written as two keywords separated by whitespace. The two presence tests are described in §6.7.

An infix or postfix operator with associativity `none` does not chain: its operand cannot itself be an unparenthesized infix or postfix application at the same binding power. A prefix operator has no associativity and repeats freely: `not not active` is valid.

Consequences of the table, each also a consequence of `rules.peg`:

```
a or b and c                 # a or (b and c)
not a = b                    # not (a = b)
not a and b                  # (not a) and b
a = b = c                    # INVALID: comparisons do not chain
1 < score < 10               # INVALID: write 1 < score and score < 10
(a = b) = c                  # valid
active = not done            # INVALID: a prefix operator is not an operand of a tighter operator
active = (not done)          # valid
```

A prefix operator applies only where an operand at its own level or a looser one is allowed. As the operand of an operator with a higher binding power, it MUST be parenthesized.

Rationale: a chain such as `1 < score < 10` reads as a range test, but under left associativity it compares a `Bool` with an `Int`. Rejecting it is reversible: a later version can give chains a meaning without changing any text accepted today.

### 6.4 Presets

An engine's preset decides which built-in operators are enabled:

| Preset | Enabled built-in operators |
|---|---|
| `standard` | all of §6.3 |
| `minimal` | `and`, `or`, `not` |
| an explicit list of operator tokens | the listed tokens, plus `and`, `or`, and `not` |

The presence tests (§6.7) are enabled under every preset. They are not operator tokens, so an explicit list does not name them. In an explicit list, `not in` is its own entry; listing `in` does not enable it. A host MUST reject a list that names a token that is not a built-in operator, including `is missing`; the error code is host-defined (§11).

A preset does not change the grammar. Every built-in operator token remains in the grammar under every preset, and the reserved words of §4.3 remain reserved. A preset disables only the built-in definition of a token; a custom definition registered for the same token stays enabled (§6.5). An expression validator MUST reject an expression that applies a token with no enabled definition with `unknown_operator`.

```
score > 1                    # under minimal: well formed, rejected with unknown_operator
```

Rationale: keeping one grammar for every preset means that the syntax a user learns does not depend on the engine, and that a disabled operator gets a specific error instead of a syntax error.

### 6.5 Custom operators and derived grammars

A custom operator is registered with an engine through the host API before the first expression is parsed. Its definition has:

| Property | Value |
|---|---|
| token | a keyword (a name), a built-in operator token including `not in`, or a symbol: 1 to 3 characters, each one of `!` `#` `&` `;` `<` `=` `>` `\` `^` `\|` `~` |
| fixity | `infix` or `prefix` |
| binding power | a positive integer |
| associativity | `left`, `right`, or `none`; infix only |
| input types | one type per operand, none optional |
| result type | a type, not optional |

The symbol alphabet leaves out `+`, `-`, `*`, `/`, and `%` for arithmetic, and `$`, `@`, `:`, and `?` for a sigil for request inputs, so both can be added later (§15).

A host MUST reject a registration with `operator_conflict` if:

1. its token is a reserved word that is not a built-in operator token, or is `is`;
2. its token is a built-in operator token, and its fixity, binding power, or associativity differs from the built-in operator with that token;
3. its fixity is neither `infix` nor `prefix`;
4. another infix or prefix operator in the engine has the same binding power but a different fixity, or the same binding power and fixity but a different associativity;
5. another definition for the same token and fixity has the same input types, or a different binding power or associativity.

The presence tests are not counted in rule 4: they are postfix forms that §6.7 places at the comparison level, and they do not conflict with custom infix operators at binding power 40.

A registration whose token and fixity match a built-in operator, with the same binding power and associativity, is an overload of that operator (§7.5) and does not change the grammar. Since the built-in operators at binding power 40 have associativity `none`, a custom infix operator at binding power 40 has it too.

An engine's grammar is derived from the set of operators made of every infix and prefix built-in operator in §6.3 and every custom operator; the presence tests enter only through the `presence` alternative below. Let b1 < b2 < … < bn be the distinct binding powers in that set. The derived grammar is `rules.peg` with the rules `expression`, `or_expr`, `and_expr`, `not_expr`, `cmp_expr`, and `cmp_op` replaced by:

```
expression  <- s level_1 s eof
level_k     <- level_k1 (s op_k s level_k1)*                  # bk infix, left
level_k     <- level_k1 (s op_k s level_k)?                   # bk infix, right
level_k     <- level_k1 (s op_k s level_k1)?                  # bk infix, none, bk other than 40
level_k     <- level_k1 (s op_k s level_k1 / s presence)?     # bk is 40
level_k     <- pre_k s level_k / level_k1                     # bk prefix
level_n1    <- operand
```

where `level_k1` names level k+1, `level_n1` names level n+1, `op_k` is an ordered choice of the infix tokens with binding power bk, and `pre_k` is an ordered choice of the prefix tokens with binding power bk. In `group` and `arguments`, `level_1` replaces `or_expr`. In `op_k` and `pre_k`:

- symbol tokens come first, longest first;
- a symbol token `t` is followed by `!'r'` for each longer symbol token `t r` of the operator set that is not in the same ordered choice, so that a token is never read as a shorter one;
- a keyword token `t` is written `'t' !id_cont`, and the built-in keyword tokens are written with their named rules (`OR`, `AND`, `NOT`, `IN`, `NOT_IN`, `CONTAINS`); `not in` comes before `in`;
- in `pre_k`, a custom keyword token is written `'t' !id_cont !'('`, so that `t(` begins a function call.

For the standard operator set, b1 to b4 are 10, 20, 30, and 40, and the derived grammar is `rules.peg`, with `or_expr`, `and_expr`, `not_expr`, `cmp_expr`, and `operand` as levels 1 to 5, and `cmp_op` as `op_4`. `scripts/check_grammar.py` builds the derived grammar of every parse file with custom operators.

Example: registering an infix keyword operator `precedes` with binding power 40 adds `'precedes' !id_cont` to `cmp_op`. Registering a prefix symbol operator `~` with binding power 50 adds a level between `cmp_expr` and `operand`: `level_50 <- '~' s level_50 / operand`. With a prefix keyword operator `t` and a function `t`, `t(x)` calls the function and `t (x)` applies the operator to `(x)`. `not(x)` applies `not`, since `not` cannot name a function. A token made of name characters, such as `_` or `_1`, is a keyword token, not a symbol: with a prefix operator `_`, a function `_`, and a field `_x`, `_(x)` calls the function, `_x` is the field, and `_ x` applies the operator.

An engine's operator set, custom types, schema, and functions MUST NOT change after it parses its first expression. A host MUST reject a later registration; the error code is host-defined (§11).

### 6.6 Limits

The **length** of an expression text is the number of octets in its UTF-8 encoding.

The **nesting depth** at a position in an expression text is the number of constructs that are open at that position: groups, list literals, function call argument lists, and prefix operator applications that began before the position and have not ended before it. A group or list literal covers the text between its brackets, an argument list covers the text between a call's parentheses, and a prefix operator application covers its operand. So an empty call `f()` covers no position and adds no depth. In a text that is cut short, a construct that never ends is open at every position after its start. The nesting depth of a text is the greatest nesting depth at any position in it.

An expression validator MUST reject with `length_exceeded` an expression text longer than its maximum length, and with `depth_exceeded` one whose nesting depth exceeds its maximum depth, in the order §7.7 gives. The default maximum length is 10,000 octets and the default maximum depth is 100. A host MAY let the deployer configure either limit to another positive value, and MUST NOT offer a way to remove them. A host MAY refuse a configured maximum depth or maximum length above the largest it supports, with a host-defined code (§11). The largest it supports MUST be at least the default, and SHOULD be at least 1,000 for depth and 1,000,000 octets for length.

```
((((score > 1))))            # nesting depth 4
not not active               # nesting depth 2
f(a, [1, 2])                 # nesting depth 2 at 1 and 2
(((1 @                       # nesting depth 3 at 1: three groups are open
f() = 'x'                    # nesting depth 0: the empty argument list covers nothing
f( ) = 'x'                   # nesting depth 1 at the space between the parentheses
```

Rationale: the limits bound the cost of parsing untrusted text (§12). The depth is defined on the text, not on a particular parser's recursion, so that every host accepts and rejects the same texts.

### 6.7 Presence tests

`x is missing` is true when `x` is missing and false when it has a value. `x is not missing` is the reverse. Both are at the comparison level of §6.3: `score is missing and active` is `(score is missing) and active`, and `score is missing = true` is a syntax error.

The operand of a presence test MUST be a field reference or a function call, alone or in parentheses, since parentheses change only grouping (§6.2); otherwise the validator MUST reject the expression with `type_mismatch`. The operand MAY have any type, including a list or struct type. The result type is `Bool`. §9.4 gives the outcome.

```
assignee is missing          # true for records with no assignee
customer.shipping is not missing
lower(name) is missing       # true when name is missing, so lower is not invoked
5 is missing                 # type_mismatch: a literal is never missing
(score) is missing           # the same as score is missing
(score > 0) is missing       # type_mismatch: the operand is a comparison, not a field or call
```

## 7. Typing

This section is normative. An expression validator MUST compute a static type for every subexpression of a well-formed expression and MUST reject the expression with the error given when a rule in this section fails.

### 7.1 Static types

| Subexpression | Static type |
|---|---|
| Integer, float, string, or boolean literal | `Int`, `Float`, `Str`, or `Bool` |
| List literal | a list whose element types are the static types of its elements |
| Field reference | the type of the field path, with an outer `?` removed |
| Function call | the function's result type, with an outer `?` removed |
| Operator application or presence test | the result type of the selected operator definition (§7.3, §7.5) |

Only the outer `?` is removed. A list type keeps the optionality of its element types: a field declared `List[Int?]` has static type `List[Int?]`.

### 7.2 Compatibility

Two static types are **comparable** when both have a primitive base type and either their base types are equal or both base types are `Int` or `Float`.

A static type A is **assignable** to a declared type T, after removing an outer `?` from T, when:

- T has a primitive base type, A has a primitive base type, and either base(A) = base(T) or base(A) is `Int` and base(T) is `Float`;
- T is a struct and A is the same struct;
- T is a list with element types U1…Um, A is a list, and every element type of A is assignable to some Ui, where an optional element type of A is assignable only to an optional Ui. A list literal with no elements is assignable to every list type.

Assignability to a custom type checks only the base type. Whether a value passes the custom type's validator is checked when the value is passed (§9.5).

### 7.3 Built-in operators

| Operator | Operand rule | Result |
|---|---|---|
| `and`, `or` | both operands have base type `Bool` | `Bool` |
| `not` | the operand has base type `Bool` | `Bool` |
| `=`, `!=` | the operands are comparable | `Bool` |
| `<`, `>`, `<=`, `>=` | the operands are comparable, and their base types are not `Bool` | `Bool` |
| `in`, `not in` | the left operand has a primitive base type; the right operand is a list literal, alone or in parentheses; every element is comparable with the left operand | `Bool` |
| `contains` | both operands have base type `Str` | `Bool` |
| `is missing`, `is not missing` | the operand is a field reference or a function call, alone or in parentheses | `Bool` |

An expression validator MUST reject an application of a built-in operator whose operands break its rule with `type_mismatch`, unless a custom definition is selected for it (§7.5).

Note: the right operand of `in` is limited to a list literal. Membership in a list field is an open issue (§15).

### 7.4 Function calls

A call to a function with p parameters, r of them required, MUST have at least r and at most p arguments, and each argument's static type MUST be assignable to its parameter's declared type. An expression validator MUST reject a call that breaks either rule with `type_mismatch`.

### 7.5 Overloads and custom operators

For an application of an operator token, the candidates are the enabled definitions with that token and fixity: the built-in definition, when the token is a built-in operator and the preset enables it, and the custom definitions, in registration order.

1. If there are no candidates, the validator MUST reject the expression with `unknown_operator`.
2. Otherwise the selected definition is the first of these that exists:
   1. the first custom definition whose input types equal the operands' static types by name;
   2. the built-in definition, if its rule in §7.3 holds for the operands;
   3. the first custom definition to whose input types the operands' static types are assignable (§7.2).
3. If no definition is selected, the validator MUST reject the expression with `type_mismatch`.

Example: with a custom `<` for `(ipv4, ipv4)` and fields `ip` and `net` of type `ipv4`, `ip < net` selects the custom definition by step 2.1. `ip < '10.0.0.1'` selects the built-in definition by step 2.2, since a literal never has a custom type and two `Str`-based operands satisfy the built-in rule. A custom `<` for `(Bool, Bool)` makes `active < done` valid, where the built-in rule rejects it.

### 7.6 Result type

The result type of an expression is the static type of its root. An expression validator MUST reject an expression whose result type is a list or a struct with `type_mismatch`. An implementation MUST report the result type of an accepted expression: a primitive type name, or a custom type name.

### 7.7 Order of checks

When an expression text breaks more than one rule, an expression validator MUST report the first error found by these steps, in order:

1. **Text.** If the text is bytes that are not valid UTF-8, or a host string that is not a sequence of scalar values (§4.1), `syntax`.
2. **Length.** If the text is longer than the maximum length, `length_exceeded`.
3. **Depth and syntax.** Read the text from the start, and stop at the first character after which no continuation could make the text well formed. If, in the part read before that point, the nesting depth exceeds the maximum depth, `depth_exceeded`. Otherwise, if the text is not well formed, `syntax`.

   Note: every prefix of a well-formed text under `rules.peg` or a derived grammar can be completed, so a parser that reads tokens left to right, checks the depth as it opens each construct, and stops at the first token it cannot use, makes this step's decision without computing anything about the language as a whole.
4. **Literals.** If a literal is out of range (§4.4), `syntax`.
5. **Names and types.** Visit the parse tree in post-order, left to right: operands before the operator applied to them, arguments before the call, earlier arguments first. Report the first of `unknown_field`, `unknown_function`, `unknown_operator`, or `type_mismatch` that a visited node breaks.
6. **Result.** If the result type is a list or a struct, `type_mismatch`.

An expression validator MAY report further errors after the first, for example to show an editor every unknown field.

```
missing = 1 1                     # syntax at the second 1, not unknown_field
missing = 9223372036854775808     # syntax for the literal (step 4), not unknown_field (step 5)
f(missing)                        # unknown_field, before unknown_function for f
name = 5 and missing > 1          # type_mismatch for name = 5
((( ... 101 times ... 1 @         # depth_exceeded: 101 groups are open before the @ ends the text's prospects
score > 1 1(((( ... 101 times     # syntax: no continuation fits after the second 1, before any group opens
```

## 8. Records

This section is normative for evaluators.

### 8.1 Record model

A record is a mapping from names to values in the JSON data model (RFC 8259): null, `true`, `false`, numbers, strings, arrays, and objects. A JSON number is the exact decimal value written. A host MAY accept its own native values in place of JSON values, under these rules: native integer and floating-point types are numbers with the value they hold; a native boolean is not a number; a native map with string keys is an object; a native sequence is an array.

Keys of a record or of a nested object that the schema does not declare are ignored.

### 8.2 Value conformance

A value conforms to a type when:

| Type | Conforming values | Value for evaluation |
|---|---|---|
| `Int` | a number with no fractional part, from −2^63 to 2^63−1 | that integer |
| `Float` | a number whose nearest IEEE 754 binary64 value, rounding ties to even, is finite | that binary64 value; zero is positive zero |
| `Str` | a string that is a sequence of Unicode scalar values | that string |
| `Bool` | `true` or `false` | that boolean |
| List `List[U1\|…\|Un]` | an array in which every element conforms to some Ui; a null element conforms only to an optional Ui | the array of element values, each the value under the first Ui, in the order written, that it conforms to |
| Struct `S` | an object (§8.4 says when its fields conform) | the object |
| Custom type | a value conforming to the base type, which the custom type's validator accepts | the base type's value |

Zero has one `Float` value, positive zero: `-0.0`, `-0`, and `-1e-400` given for a `Float` field all have the value 0.0, as does a host's native negative zero.

So `5.0` conforms to `Int` with the value 5, and `5` conforms to `Float` with the value 5.0. `5.5` does not conform to `Int`, `'5'` conforms to neither, and the JSON number `9007199254740993` given for a `Float` field has the value 9007199254740992.0. A number too large for binary64, such as `1e400`, does not conform to `Float`. In a list whose element type is a union, an element takes the value of the first member it conforms to: in `List[Int|Float]` the element `9007199254740993` keeps that value, and in `List[Float|Int]` it becomes 9007199254740992.0, so a `unique` constraint can hold for one and fail for the other.

A value of a field conforms when it conforms to the field's type and every constraint on the field holds (§8.3).

### 8.3 Constraint checking

Constraints are checked as §5.6 states, on the value for evaluation. A `pattern` matches when the whole string matches the I-Regexp, per RFC 9485.

### 8.4 Field conformance

A field of a record, or of an object that is a struct value, conforms when:

- the field is required, and its value is present, not null, and conforms; or
- the field is optional, and its value is absent, null, or conforms.

A struct value conforms when every field of the struct conforms. A record conforms to a schema when every top-level field conforms.

### 8.5 Validation modes

An evaluator MUST validate each record against the schema before evaluating expressions against it, in one of two modes, chosen when the engine is created. The default mode is loose.

- **strict**: for a record that does not conform, the evaluator MUST report `record_validation` and MUST NOT evaluate expressions against that record.
- **loose**: the evaluator MUST treat as missing each innermost non-conforming field path, MUST report a warning with the code `record_validation` naming each such path, and MUST then evaluate expressions against the record.

The innermost non-conforming field path is the path of the deepest field that does not conform:

- A struct value whose own value is not an object, such as the string `"oops"` for a struct-typed field, makes that field path missing, and every path below it.
- A struct value with a non-conforming field makes only that field path missing. Its other fields keep their values.
- A list with a non-conforming element, or one that breaks a list constraint, makes the whole list field missing.

A struct value one of whose required fields was made missing no longer conforms as a whole. Referenced as a whole, as an argument or in a presence test, it is missing (§9.2). Its conforming fields still have their values through their own field paths.

Values are never converted between types except as §8.2 states for numbers. The string `'600'` does not conform to `Int`.

## 9. Evaluation

This section is normative for evaluators and, through §10.1, for SQL targets.

### 9.1 Outcomes

Every subexpression of an expression has, for a given record, one outcome: a value of its static type, **unknown**, or **error**. For a subexpression of type `Bool`, the outcomes are true, false, unknown, and error.

Unknown means that a value the subexpression needs is missing. Error means that an evaluation error decided the outcome.

### 9.2 Field references

A field reference has the value at its field path in the validated record. It is unknown when the path is missing: when the record has no value at the path or at any prefix of it, when the value there or at any prefix is null, or when record validation made the path missing (§8.5). A struct-typed field path whose struct value no longer conforms as a whole (§8.5) is unknown.

### 9.3 Logical operators

`not`, `and`, and `or` follow three-valued logic, extended to error:

| a | b | `not a` | `a and b` | `a or b` |
|---|---|---|---|---|
| true | true | false | true | true |
| true | false | false | false | true |
| true | unknown | false | unknown | true |
| true | error | false | error | true |
| false | false | true | false | false |
| false | unknown | true | false | unknown |
| false | error | true | false | error |
| unknown | unknown | unknown | unknown | unknown |
| unknown | error | unknown | error | error |
| error | error | error | error | error |

`and` and `or` are symmetric, so the table lists each unordered pair once. The rule behind it: error behaves as unknown, except that a result that would be unknown is error when either operand is error.

### 9.4 Comparison, membership, containment, and presence

For `=`, `!=`, `<`, `>`, `<=`, `>=`, and `contains`: if either operand is error, the outcome is error; otherwise, if either is unknown, the outcome is unknown. Otherwise:

- Numbers compare by exact mathematical value. An `Int` and a `Float` are compared without rounding either.
- Strings are equal when they are the same sequence of scalar values. `<`, `>`, `<=`, and `>=` order strings lexicographically by scalar value. Comparison is case-sensitive and does not depend on locale or collation.
- Booleans are equal when both are true or both are false.
- A value of a custom type compares as a value of its base type.
- `a != b` is `not (a = b)`.
- `a contains b` is true when the scalar values of `b` occur contiguously in `a`, and false otherwise. Every string contains the empty string.

For `x in [e1, …, en]`: if `x` is error, the outcome is error. Otherwise it is the outcome of `x = e1 or … or x = en` under §9.3; with no elements it is false, for every `x` including unknown. `x not in L` is error when `x` is error, and otherwise `not (x in L)`; with no elements it is true, for every `x` that is not error.

For `x is missing`: true when `x` is unknown, false when `x` has a value, error when `x` is error. `x is not missing` is false, true, and error in those cases.

### 9.5 Function calls

An evaluator evaluates a function call as follows:

1. Evaluate the arguments.
2. If an argument is error, the call is error, and the evaluator MUST NOT invoke the implementation.
3. If an argument is unknown and its parameter is required, the call is unknown, and the evaluator MUST NOT invoke the implementation.
4. Otherwise, convert each argument to its parameter's declared type: an `Int` value passed as `Float` becomes the nearest binary64 value, rounding ties to even, and an element passed to a list parameter with a union element type takes the value under the first member, in the order written, that it conforms to, as in §8.2. If a converted value does not conform to the parameter's type (§8.2, without constraints), including a value its custom type's validator rejects, the call is error and the evaluator MUST NOT invoke the implementation.
5. Invoke the implementation with the converted values, passing null for each optional parameter whose argument is unknown or omitted. The implementation therefore receives, for each parameter, either null for an optional parameter or a value of the parameter's declared type.
6. If the implementation returns null and the result type is optional, the call is unknown. If it returns a value that conforms to the result type (§8.2, without constraints), the call has that value, with negative zero replaced by positive zero.
7. Otherwise the call is error: when the implementation fails, when the engine has no implementation for the function, when it returns null for a required result type, or when it returns a non-conforming value.

### 9.6 Custom operators

An application of a custom operator is error when any operand is error, and otherwise unknown when any operand is unknown; in both cases the evaluator MUST NOT invoke the implementation. Otherwise the evaluator converts and checks the operands as §9.5 step 4 does for arguments, then invokes the implementation; a failure, or a result that does not conform to the result type, is error. A result of negative zero is replaced by positive zero.

### 9.7 Reporting outcomes

An evaluator MUST make the outcome of each expression for each record available to its caller as true, false, unknown, or error, or, for an expression of another type, as its value, unknown, or error. It MUST report an error outcome with the code `evaluation`.

An error outcome never matches (§9.8), and an evaluation error never becomes a value passed to a function or operator (§9.5, §9.6). An evaluation error that does not decide the outcome, such as one under `or` whose other operand is true, need not be reported, since §9.9 lets an evaluator skip the operand that would produce it.

An evaluation error MUST NOT stop the evaluation of other expressions or other records.

Note: richer reporting, such as which subexpression failed, a trace of the evaluation, and the position of the failing call, is an open issue (§15).

### 9.8 Matching

Only an expression whose result type is `Bool` can match. It **matches** a record when its outcome for that record is true. An outcome of false, unknown, or error does not match.

The result type is the one §7.6 reports, so an expression whose result type is a custom type with base type `Bool` cannot match: for a field `flag` of such a type, matching `flag` is `type_mismatch`, while `flag and true` and `not flag` have result type `Bool` and can match. The outcome of `flag` is still its value (§9.7).

An evaluator asked whether an expression of another result type matches a record MUST reject the expression with `type_mismatch`, and MUST NOT treat a value of another type as true or false.

Note: a host feature that uses a numeric value, such as a score, is outside this specification. It is not matching.

### 9.9 Evaluation order

An evaluator MAY evaluate operands in any order. It MAY skip an operand only when the outcomes already known decide the outcome whatever the skipped operand's outcome is: the other operand of `and` is false, or the other operand of `or` is true. Function and custom operator implementations are invoked only as §9.5 and §9.6 allow; an evaluator MAY invoke them any number of times, including not at all, when it skips an operand.

Example: `false and f(x)` is false whether or not `f` runs. `missing_field > 1 and f(x) > 1` has to evaluate `f(x)`: if `f` fails the outcome is error, if `f(x) > 1` is false it is false, and otherwise it is unknown.

Note: under these rules the outcome does not depend on the order of evaluation. An implementation of a function behaves as this section assumes only if it is deterministic and has no side effects; that is the developer's responsibility.

## 10. SQL targets

This section is normative for SQL targets.

### 10.1 Required equivalence

For every engine, every expression E with result type `Bool` that a SQL target compiles, and every table whose rows each correspond to a conforming record, the rows the compiled predicate selects MUST be exactly the rows whose records E matches (§9.8), among the records for which E's outcome is not error.

A row corresponds to a record when each field path maps to a column, a missing value is SQL NULL, every other value is the column's value, and each `Str`-based field maps to a text column or expression, which compares by the column's characters rather than by a type such as Postgres `uuid`.

This requirement does not cover rows that correspond to non-conforming records, since a SQL target does not validate rows. A database's own constraints are the equivalent of record validation there.

### 10.2 Construction

A SQL target MUST build the predicate only from:

1. identifiers for field paths, quoted by the dialect's identifier quoting, or column expressions the developer mapped to a field path;
2. operator and keyword text from the target's own fixed table;
3. the names of functions the developer has configured as available in SQL (§10.4);
4. placeholders for parameters.

Every literal in the expression MUST become a bound parameter, or part of one. A SQL target MUST NOT place expression text in the predicate by any other route.

### 10.3 Rendering

A SQL target MUST render each construct so that §10.1 holds. In particular:

- SQL's three-valued logic over NULL gives the results of §9.3 and §9.4 for unknown when missing values are NULL; a target MUST NOT add tests that change those results.
- String equality, ordering, and containment MUST be by scalar value, for example with a binary or `C` collation, whatever the column's default collation.
- `x in []` MUST select no rows and `x not in []` MUST select every row.
- `contains` with an empty right operand MUST be true for every non-NULL left operand.
- Comparisons between `Int` and `Float` values MUST be exact.
- `x is missing` and `x is not missing` render as `IS NULL` and `IS NOT NULL` on the column or function call.

Note: these requirements have costs in some databases. In Postgres, a comparison with `COLLATE "C"` on a column with another collation cannot use that column's default B-tree index, and comparing a `bigint` with a `double precision` converts both to floating point, so an exact comparison needs a cast to `numeric`.

### 10.4 Unsupported constructs

A SQL target MUST raise `unsupported` rather than produce an approximation when it cannot satisfy §10.1 for an expression, including for: a field path with no column; a presence test on a struct-typed field with no column; a custom operator for which the target has no rendering; a list literal anywhere other than the right operand of `in` or `not in`; an expression whose result type is not `Bool`; and a call to a function the developer has not configured as available in SQL.

A developer configures a function as available in SQL by mapping it to a database function, in the same way as a column mapping. §10.1 holds for a call to it only when the database function behaves as the in-process implementation does under §9.5: it returns NULL when a required argument is NULL; it accepts NULL for an omitted optional argument; it returns the same value for the same arguments; it does not depend on the sign of a zero, which a column can hold and a record cannot; and it never raises an error for any argument values that conforming records can supply, returning NULL where the in-process implementation fails. A target cannot check these properties; configuring the function asserts them.

Rationale: a database function that raises an error usually aborts the whole query, and the rows owed for every other record are lost with it. Requiring NULL where the in-process implementation fails keeps one failing record from changing the result for the rest; that record's outcome is error in process and unknown in SQL, and neither matches.

### 10.5 Corpus runs

A SQL target runs every eval case of the corpus. In a corpus run, each leaf field path of primitive or custom type maps to a column, struct and list fields have no column of their own, and no function is configured for SQL. So:

- a case with `"sql": "unsupported"`, and a case with a `reject` field, MUST fail to compile with `unsupported`;
- every other case MUST compile, and the rows it selects from a table of the file's conforming records MUST be the case's `matches`, leaving out the records the file lists as non-conforming.

A target whose host cannot load a file's schema fails that file's cases. A case whose `xfail` map names the host and the target, as in `python/postgres`, is an expected failure for that target.

## 11. Error codes

This section is normative. Every error an implementation reports for schema text, expression text, a record, an evaluation, or a compilation MUST carry one of these codes as a string that a caller can read. Messages are not normative.

| Code | Reported by | When | Section |
|---|---|---|---|
| `schema_parse` | schema processor | Schema text does not match `schema`, is not a sequence of scalar values, holds an out-of-range literal, or nests deeper than the processor's bound | §4, §5, §5.11 |
| `schema_validation` | schema processor | A parsed schema breaks a rule of §5.8, or a `pattern` breaks a limit of §5.11 | §5.6–§5.8, §5.11 |
| `syntax` | expression validator | Expression text does not match the grammar, is not a sequence of scalar values, or holds an out-of-range literal | §4, §6.1, §7.7 |
| `length_exceeded` | expression validator | The text is longer than the maximum length | §6.6 |
| `depth_exceeded` | expression validator | The nesting depth exceeds the maximum depth | §6.6 |
| `unknown_field` | expression validator | A field reference is not a field path of the schema | §6.2 |
| `unknown_function` | expression validator | A call names an undeclared function | §6.2 |
| `unknown_operator` | expression validator | An operator token has no enabled definition | §6.4, §7.5 |
| `type_mismatch` | expression validator, evaluator | An operand, argument, presence test, or result type breaks §7, or matching is asked of an expression that is not `Bool` | §7, §9.8 |
| `record_validation` | evaluator | A record does not conform: an error in strict mode, a warning in loose mode | §8.5 |
| `evaluation` | evaluator | An expression's outcome for a record is error | §9.7 |
| `unsupported` | SQL target | The target cannot compile the expression equivalently | §10.4 |
| `operator_conflict` | expression validator | A custom operator registration breaks §6.5 | §6.5 |

The list is closed: a new code is added only by changing this document. A host MAY define further codes for errors in its own API that are not about schema text, expression text, records, evaluation, or compilation, such as an invalid option, a rejected custom type registration (§5.7), an unknown token in a preset list (§6.4), or a registration after the first parse (§6.5).

## 12. Security considerations

[`docs/security.md`](../docs/security.md) states the threat model: an attacker controls the full text of expressions, and the developer controls the schema, registrations, column mappings, and process. The requirements of this document that carry the guarantees there are:

- **The schema is an allowlist.** §6.2 and §7.5 reject every field, function, and operator the engine does not declare.
- **User text never executes.** §10.2 makes every literal a parameter; §9 gives literals no other role.
- **Emitted SQL comes from the developer or is a parameter.** §10.2 lists the only four sources.
- **Only registered callables run.** §9.5 and §9.6 invoke only declared functions and registered operators.
- **Parsing cost is bounded.** The language has no loops, recursion, or definitions, and §6.6 bounds the length and nesting depth of an expression. That bounds the work of parsing and type checking, and the number of operations an evaluation performs. It does not bound the size of the records evaluated, the cost of developer functions and validators, or the cost of running the compiled SQL.
- **One meaning on every target.** §9 and §10.1.

A `pattern` constraint is an I-Regexp (§5.6), which can be matched in time linear in the input; an implementation SHOULD use a linear-time matcher, because records often come from untrusted users.

Schemas are trusted. An implementation that accepts schemas from untrusted parties SHOULD bound schema size, struct nesting, and the number of field paths, because §5.9 can produce a number of paths exponential in the length of the schema text.

A browser-side expression validator is a convenience for users and protects nothing on the server. A deployment that accepts expressions over a network relies on validation by the server's own implementation.

## 13. Worked example

This section is non-normative. It applies this specification to one schema, one expression, and four records.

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

| id | Record | Validation | `score < 600 and state_code in [...]` | `meta.tier >= 2` | Outcome | Matches |
|---|---|---|---|---|---|---|
| 1 | `{"id": 1, "score": 580, "state_code": "CA", "meta": {"tier": 1}}` | conforms | true | false | false | no |
| 2 | `{"id": 2, "score": 700, "state_code": "CA", "meta": {"tier": 1}}` | conforms | false | false | true | yes |
| 3 | `{"id": 3, "state_code": "CA", "meta": {"tier": 1}}` | conforms; `score` is optional and absent | unknown | false | unknown | no |
| 4 | `{"id": 4, "score": 580, "state_code": "California", "meta": {"tier": 0}}` | `state_code` breaks `exactLength`; `meta.tier` breaks `min`; both missing, with warnings | unknown | unknown | unknown | no |

What does not appear: no function is called, so no outcome is error. Only `meta.tier` is made missing in record 4; `meta` referenced as a whole would also be unknown, because a required field of it failed (§8.5).

A SQL target compiling this expression, with `score` as a nullable column, selects row 2 among rows 1 to 3. Row 4 does not conform, so §10.1 does not cover it: a database holding it as written selects it, since `580 < 600` is true and `'California'` is not in the list.

## 14. Current state of implementations

This section is non-normative. It summarizes where the hosts disagree with this specification as of 2026-12-06. The authoritative list is the `xfail` map on each corpus case, which names each host or SQL target that fails the case and why. An expected failure records a known gap; a case without one is evidence of conformance for that case only, not for every requirement the corpus does not test.

The Rust core, the reference implementation (§3.6), passes every case, including each eval case's `unknown` and `error` lists. It has no SQL targets yet. Its WebAssembly builds take a configured maximum depth up to 250; its native builds take 1,000 (§6.6, ADR 008). The table covers the other hosts.

| Area | Python | Go | TypeScript |
|---|---|---|---|
| Truncated input (§6.1) | `IndexError` instead of a `syntax` error | conforms | conforms |
| Undeclared functions (§6.2) | accepted | conforms | conforms |
| Built-in operator types (§7.3) | not checked | accepts `=` between lists; checks only the first list element | same as Go |
| Function arity and argument types (§7.4) | not checked | conforms | conforms |
| Custom operators (§6.5, §7.5) | every operator left-associative; prefix operators not type-checked | every operator left- or right-associative | same as Go |
| List or struct result (§7.6) | accepted | accepted | accepted |
| Non-`Bool` matching (§9.8) | truthiness | truthiness | truthiness |
| Integer range (§4.4) | any size accepted | conforms | rounded to a JavaScript number |
| Limits (§6.6, §7.7) | none | depth counted by parser recursion; length reported as `syntax`; a bad character is reported before the depth limit | same as Go |
| Chained comparisons and `not` as a comparison operand (§6.3) | accepted | accepted | accepted |
| `not internal`, `1and`, uppercase keywords (§4.3, §4.4, §6.3) | `not internal` fails; `1and` accepted | same; `AND` reported as `unknown_field` | same as Go |
| Control characters and unpaired surrogates in strings (§4.4) | accepted | accepted | accepted |
| Whitespace and commas (§4.4, §6.2) | accepts `lower (x)`, `a . b`, `['a' 'b']` | same | same |
| Presence tests (§6.7) | none | none | none |
| Error order (§7.7) | cannot be checked: errors have classes, not codes | reports `unknown_field` before a later syntax error or out-of-range literal | same as Go |
| Missing values and errors (§9) | errors turned into false by `and` and `or`, so `not` can match; `is_null(field)` never sees null for an absent field | same | same |
| Outcome reporting (§9.7) | none | none | none |
| Record numbers (§8.2) | `5.0` rejected for `Int`; integers kept exact in `Float` fields; out-of-range integers and `1e400` accepted | compares numbers as float64; `1e400` accepted | all numbers are JavaScript numbers; `1e400` accepted |
| Record validation (§8) | custom type validators not run; struct fields not validated; unpaired surrogates accepted | struct fields not validated; unpaired surrogates become U+FFFD | struct fields not validated; unpaired surrogates accepted |
| String order (§9.4) | conforms | conforms | UTF-16 code unit order |
| Schema grammar (§5) | type names only inside `List[...]`, no space before `\|`; no `?` on parameters or results; no list results; several declarations per line; optional commas in constraints; reserved words accepted as names | same, except `?` on parameters and results works | same as Go |
| Schema validation (§5.6, §5.8) | constraint keys, kinds, and patterns unchecked; cycles through lists, structs named like primitives or reserved type names accepted | same, and optional parameter order unchecked | same as Go |
| Pattern limits (§5.11) | not checked | not checked | not checked |
| Presence test operand in parentheses (§6.7), `_` as a keyword operator token (§6.5) | no presence test; `_(x)` read as the operator | same | same |
| Error codes (§11) | error classes only, so the corpus runner maps each code to a class and cannot tell `syntax` from `unknown_field`; `decision_validation` is not yet `record_validation` | conforms, except `decision_validation` | same as Go |
| SQL targets (§10) | Postgres: `contains` binds its parameters in the wrong order when both operands are literals, and compares `bigint` with `double precision` in floating point; both targets compile non-`Bool` expressions and emit any declared function | rows not yet compared against databases; both targets compile non-`Bool` expressions and emit any declared function | no SQL targets |

## 15. Open issues

These are changes that real use has asked for and that this specification does not yet define. Each is decided here, in this document, before any host implements it. None has a tracking issue yet. Sources: the findings of the playground built on Amino (amino-playground commit `32d39b3`, `docs/amino-findings.md` and friction log entries F1 to F30, a private notes repository), and the ADRs.

"Additive" means the change could be made without changing the meaning of any text accepted today.

### 15.1 Language changes

| # | Issue | What was wanted | Additive today? | Source |
|---|---|---|---|---|
| 1 | Membership in a list field | `'bug' in labels`, `workflow in counted_workflows`, rendered by every SQL target | yes: `'a' in tags` is `type_mismatch` today | findings: issue routing, events, audience; F6, F26 |
| 2 | Dates, times, and durations | `pushed_at > now - 28d`, `p50_last10 > 10m`, comparisons that respect time zones | yes: §5.3 reserves the type names and §4.4 keeps `10m` from being two tokens | findings: six domains; F16, F24 |
| 3 | Request inputs | `doc.owner_id` compared with the current user, `days_between(pushed_at, today)` with today's date, thresholds and a flag key, each supplied per request and bound as a SQL parameter instead of read from the record | yes, with inputs declared in the schema or a sigil, since §6.5 keeps `$ @ : ?` free | findings: six domains; F11, F21, F29 |
| 4 | Error positions and evaluation traces | a structured position for every error, an explain or trace of which subexpression failed | yes: §9.7 already reports error outcomes | findings: evaluation and diagnostics; F8, F9, F13, F18, F20 |
| 5 | Arithmetic and unary minus | `signal_s > warn_s * 2` (a measured time against twice a threshold); `-amount > 500` | yes: §6.5 keeps `+ - * / %` free and binding powers 50 to 90 are unused | F17, F25 |
| 6 | String escapes | a literal for `Women's Tech Breakfast` or `Joe's Coffee` | yes for a doubled quote, no for a backslash (§4.4) | ADR 005; F8 |
| 7 | Case-insensitive comparison | a case-insensitive `=` or `contains` that every target renders the same way | yes | findings: issue routing, budget |
| 8 | Regular expression match | an operator that matches an I-Regexp, the dialect `pattern` already uses | yes | findings: budget |
| 9 | Prefix and suffix match | `title starts_with 'RFC'`, `email ends_with '.edu'` | yes | findings: budget |
| 10 | A specified bucketing function | `bucket(user_id, flag_key) < 20` that every host and database computes identically | yes | findings: feature flags |
| 11 | Line breaks in expressions | a long expression written across lines | yes | findings: the language |
| 12 | Portable custom operators, custom types, and presets | a schema text form for custom operators such as `has`, custom types with their base types, and the preset, carried by schema export, with per-dialect SQL renderings | yes | ADR 005 consequence 4; findings: extending Amino |
| 13 | Schema export in JSON, with a language version | a JSON form of the schema including operator signatures and the version of this document it follows | yes | ADR 002 decision 5; ADR 005 consequence 4 |

### 15.2 Rule-set and host features

These are about how several expressions are combined or how a host uses outcomes, which §3.7 places outside this specification today. Each needs a decision on whether rule sets enter the specification.

| # | Issue | What was wanted | Source |
|---|---|---|---|
| 14 | Rule sets and match modes | `all`, `first`, `inverse`, and `score` defined in terms of outcomes, including what unknown and error mean for each | Fable review of PR #27 |
| 15 | Failing closed and an explicit otherwise | a last rule `target: otherwise` that applies only when every earlier rule's outcome is false, where a catch-all `true` graded a record with no recorded median as on target; a hold or deny rule whose outcome is error counting as applied | F28; findings: deploy holds, access policy |
| 16 | Outcomes separate from rule ids | two rules, slow and burning, giving one level `warn`, with a flag beside the level saying which fired | F27 |
| 17 | Access to the previous verdict | "stay urgent until the median is under 9 minutes", so a level needs a margin to change and does not flap at a line | findings: CI budget |
| 18 | Expected outcomes carried with rules | each rule set lists sample records and the verdict each should get, checked mechanically | findings: "a way to say what a rule should decide" |
| 19 | Named, reusable conditions | one condition, such as "not in this edition", defined once and used by several rules and a saved query; it would stay non-recursive to keep §12's bound | F15; findings: events, deploy holds |

### 15.3 Needs an ADR first

| # | Issue | What was wanted | Source |
|---|---|---|---|
| 20 | Aggregates | `percentile(signal_s, 90) <= 5m over runs where branch = default_branch in last 28d`; `count(signal_s > warn_s) / count() <= 0.1`, as SQL has `percentile_cont` and `count(*) filter (where ...)`. ADR 005 lists aggregation as a non-goal, so this needs an ADR that revisits it. The way that changes nothing today is the one the playground used: the host computes the number and stores it on each record as a field. | F23; findings: CI budget |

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
- The Unicode Consortium, "The Unicode Standard", for scalar values, general categories, and the `White_Space` property.

### 16.2 Informative references

- [`docs/security.md`](../docs/security.md): threat model and guarantees.
- [`docs/schema-language.md`](../docs/schema-language.md) and [`docs/expression-language.md`](../docs/expression-language.md): guides to the two languages.
- [`docs/targets.md`](../docs/targets.md): the targets that ship with the hosts.
- ADRs 002, 003, 004, 005, 006, and 007 in [`docs/adr/`](../docs/adr/).
- `pe`, the PEG library the grammar check uses: <https://github.com/goodmami/pe>.
