# ADR 007: The Specification Is Normative

**Date**: 2026-12-06
**Status**: Accepted (2026-12-06). Robert signed off on the choices below and approved merging after the review fixes were reviewed.
**Supersedes**: ADR 002 decision 3 and its consequence "Python correctness is the specification for all other implementations"; the sentence in ADR 005 requirement 5 that makes Python the reference implementation; the rule in `spec/conformance/README.md` that disagreements between Python and the corpus are decided case by case.
**Amended by**: [ADR 008](008-the-rust-core-is-the-reference-implementation.md), which makes the Rust core the reference implementation in place of Python (decision 5), and rules R24 to R31 below, which make the language version 0.2.

## Context

Amino has three hosts, Python, Go, and TypeScript, and they are meant to accept the same expressions, reject the same ones with the same error codes, and return the same records. Until now, what "the same" meant was split between three sources that did not agree:

- **ADR 002 decision 3** made Python the reference implementation: "Python correctness is the specification for all other implementations." ADR 005 repeated it.
- **The grammars were incomplete.** `amino.abnf`, an ABNF grammar of the schema language, was added in 600ea57 (September 2025). It was deleted in 3881842 (February 2026), when the PEG grammars were moved out of `docs/plans/2026-02-19-rewrite-design.md` into their own files, and nothing replaced it. The PEG grammar for expressions, now `spec/grammar/rules.peg`, was schematic: its core rule was `expr <- atom (op atom)*`, and it said operator parsing "is driven by the Pratt parser's dynamic operator table, implemented in python/amino/rules/parser.py".
- **The corpus had no tie-breaker.** `spec/conformance/README.md` said that when Python and the corpus disagree, "it is decided case by case which" is wrong.

So the answer to "what does this expression mean?" was, in the end, whatever Python's parser did. The Go and TypeScript hosts were written against the corpus and enforce rules Python does not, which made Python's authority a fiction in some places and binding in others. The corpus could only describe a disagreement when exactly one host had it.

Robert's direction, 2026-12-06: the spec is the target, outside any programming language, with compliance checked against the grammar. A PEG grammar is acceptable; ABNF is not required. Rust should become the reference implementation, and the specification outranks it.

The first draft of the specification was reviewed by three models on 2026-12-06: Astra (portability and precision), Fable (language design), and Neon (readability and decision readiness). Their recommendations are shown beside each choice below. A Rust core spike (draft PR #28) implemented the draft and listed the places it found ambiguous; the ones the reviews had not covered are rules R18 and R19. A second round of the same three reviews, at 8169dcb, found the gaps closed by rules R20 to R23.

## Decisions

### 1. `spec/` is normative

The specification is [`spec/SPEC.md`](../../spec/SPEC.md), the grammars in `spec/grammar/`, and the corpus in `spec/conformance/`. Every implementation conforms to it. SPEC.md defines conformance per role (schema processor, expression validator, evaluator, SQL target), the error codes, typing, evaluation including missing values and errors, and what a SQL target must preserve.

**Why**: an implementation can be wrong, and a team porting Amino to a new language needs something to read other than another implementation's source.

### 2. The grammars are complete PEG, and ABNF is not restored

`spec/grammar/schema.peg` and `spec/grammar/rules.peg` are complete and normative. `rules.peg` is the full expression grammar for the standard operator set, built as one rule per precedence level from the table in SPEC.md §6.3. SPEC.md §6.4 and §6.5 say how presets and custom operators change it: presets do not; custom operators add or extend levels by a stated construction.

The ABNF grammar is not brought back, even as an appendix. Nothing in this change was written in ABNF, so there was nothing to keep.

**Why PEG**: ordered choice and lookahead express keyword boundaries (`not` versus `nothing`, `not in` versus `not internal`) and reserved words directly. ABNF cannot say "a name that is not a reserved word" without a side rule. PEG is also how the schema grammar was already written, and how the hosts' parsers behave.

### 3. Conformance is checked mechanically

`scripts/check_grammar.py` builds parsers from both grammars with a pinned PEG library (`pe` 0.6.0, locked in `scripts/check_grammar.py.lock`) and runs every corpus case against them. Each reject case states whether its text is well formed, so a limit that rejects malformed text can be tested too. The script also derives the grammar of SPEC.md §6.5 from the operator table, checks that it is `rules.peg` for the standard set, and checks the parse files that declare custom operators against their derived grammars. `just check-spec` runs it, and `just test` runs it before the host suites.

Each host's conformance runner runs the corpus against that host, and the Python integration suite runs the eval corpus through the Postgres and ClickHouse targets. A case records an expected failure per host, or per host and SQL target, in an `xfail` map, so a case can describe a disagreement that several hosts share.

### 4. No implementation decides behavior

When an implementation and the specification disagree, the implementation has a bug or the specification has a gap. If the specification is silent or ambiguous, it is changed first, with corpus cases. Otherwise the implementation records an `xfail` with a reason and is fixed. A corpus case is never changed to match a host unless SPEC.md changes in the same pull request.

### 5. A reference implementation has no authority

A reference implementation is a host the project keeps complete and current as a working example. It conforms to the specification like any other host and does not decide behavior.

Python is the reference implementation today. A Rust implementation is planned to replace it as the reference. The Rust work is future work with its own ADR; this decision only fixes its standing: when it exists, the specification outranks it as it outranks Python now.

### 6. Language changes start in the specification

A change to what the language accepts or means lands in this order: SPEC.md, the grammars if the syntax changes, corpus cases with `xfail` markers for each host that lacks the change, then each host. SPEC.md §15 lists the open issues from the playground and the CI budget domain, split into language changes, rule-set features, and aggregates, which need an ADR first.

## Choices in version 0.1

Writing a complete specification meant deciding questions the old documents left open or answered differently. Each choice is in SPEC.md. Where the corpus can express it, it has cases, marked as expected failures on every host that disagrees.

**Sign-off.** On 2026-12-06 Robert accepted the reviewers' consensus: keep the choices as first written, except that choice 4 is reversed so chained comparisons are a syntax error; the error half of choice 1 is tightened so an evaluation error never counts as a match and is reported; the presence test ships in this version with three-valued logic (choice 18); and `decision_validation` is renamed `record_validation` (choice 19).

| # | Choice, as decided | Why / trade-off | Astra | Fable | Neon | Status |
|---|---|---|---|---|---|---|
| 1a | Missing values use three-valued logic, as SQL does (§9.2–§9.4). | The only option where SQL is the exact equivalent without rewriting predicates. Cost: a comparison with a missing field is unknown, so `status != 'closed'` drops records with no status; the presence test (18) covers that. | keep | keep | keep | Accepted 2026-12-06 |
| 1b | An evaluation error is its own outcome, error. It is never a match, never passed to a function as null, and is reported with the code `evaluation` (§9.1, §9.5, §9.7). | The first draft folded errors into unknown, so `is_null(lookup(id))` matched when `lookup` failed, and nothing had to report it: the deny rule that failed open in the playground. Errors still behave as unknown in the truth tables, so the outcome does not depend on evaluation order. | keep errors unknown in the logic, with reporting observable | change | keep unknown for 0.1, revisit | Accepted 2026-12-06, changed |
| 2 | `x in []` is false and `x not in []` is true, for every `x` that is not error (§9.4). | The zero-element case of the definition, with no special rule; Postgres gives the same for `NULL = ANY('{}')`. | keep | keep | keep | Accepted 2026-12-06 |
| 3 | A prefix operator is never the operand of a tighter operator: `active = not done` is a syntax error (§6.3). | Keeps one rule per precedence level. Rejecting can be undone later; accepting cannot. | keep | keep | keep | Accepted 2026-12-06 |
| 4 | Comparisons do not chain: `a = b = c` and `1 < score < 10` are syntax errors (§6.3). | Was left-associative. A chain reads as a range test but compares a `Bool` with an `Int`; `a = b = c` over three `Bool` fields was accepted with a surprising meaning. Postgres rejects both. Rejecting leaves room to give chains a meaning later. | change | change | change | Accepted 2026-12-06, reversed |
| 5 | The same reserved words in both languages and under every preset; a disabled built-in operator is rejected with `unknown_operator` (§4.3, §6.4). | One syntax across engines, and a specific error instead of a syntax error. | keep | keep, and reserve every letter case | keep | Accepted 2026-12-06 |
| 6 | No whitespace between a function name and `(`, or around `.` in a field path (§6.2). | Keeps a path one token and gives `t(` and `t (` distinct meanings when a function and a prefix keyword operator share a name. | keep | keep | keep | Accepted 2026-12-06 |
| 7 | Commas are required between list elements and between constraints (§4.4, §5.6). | A missing separator should not silently add an element; `[1 -2]` would be ambiguous once arithmetic exists. | keep | keep | keep | Accepted 2026-12-06 |
| 8 | One declaration per line in a schema (§5.1). | Readable files and line-oriented error messages. | keep | keep | keep | Accepted 2026-12-06 |
| 9 | List element types are full types: `List[Int?]`, `List[List[Int]]`, spaces around `\|` (§5.3). | Matches ADR 004. Optional elements need equality rules, now in §5.6. | keep | keep | keep | Accepted 2026-12-06 |
| 10 | Constraint strings are single-quoted, like expression strings (§4.4). | One literal grammar, so escapes, when added, fix both languages at once. The old docs and ADR 004 showed double quotes, which every host already rejected. | keep | keep | keep | Accepted 2026-12-06 |
| 11 | Constraint keys are a closed set checked against the field type; `format` and `exactItems` are gone; `pattern` is an I-Regexp (RFC 9485) (§5.6). | A misspelled key fails at load time, and I-Regexp is the one regex dialect every host can implement the same way, in linear time. `exactLength` without `exactItems` is a small asymmetry. | keep | keep; restore `exactItems` or drop `exactLength` | keep | Accepted 2026-12-06, as written |
| 12 | New error code `length_exceeded`; defaults of 10,000 UTF-8 octets and nesting depth 100, with depth defined on the text (§6.6). | Octets measure cost; a depth defined on the text, not on a parser's recursion, lets every host agree at the limit. | keep | keep | keep | Accepted 2026-12-06 |
| 13 | Syntax errors are reported before semantic ones, and semantic errors in post-order, left to right (§7.7). | Deterministic errors across hosts; the playground hit a type error reported for text that had not parsed. | keep | keep | keep | Accepted 2026-12-06 |
| 14 | Strings compare by Unicode scalar value everywhere, including SQL (§9.4, §10.3). | The only order every target can match. Cost: Postgres needs `COLLATE "C"`, which a default-collation index cannot serve. | keep | keep | keep, with a note on indexes | Accepted 2026-12-06 |
| 15 | Loose record validation makes only the innermost non-conforming field path missing (§8.5). | One bad nested field should not hide its siblings. | keep | keep | keep | Accepted 2026-12-06 |
| 16a | An expression whose result is a list or struct is rejected (§7.6). | No target can use such a result. | keep | keep | keep | Accepted 2026-12-06 |
| 16b | Function arguments widen `Int` to `Float`, and nothing narrows (§7.2). | Prevents silent truncation. | keep | keep | keep | Accepted 2026-12-06 |
| 16c | Optional parameters come last (§5.8). | Keeps positional calls unambiguous. | keep | keep | keep | Accepted 2026-12-06 |
| 17a | Fields, functions, and structs share one namespace (§5.8). | One name means one thing in a schema. Cost: `address: address` with `struct address` is rejected while `email: email` is allowed, since custom types are not in the namespace. | keep | split into values and types | keep | Accepted 2026-12-06, as written |
| 17b | No struct is named like a primitive type or a custom type (§5.8). | A type name always means one type. | keep | keep | keep | Accepted 2026-12-06 |
| 17c | No struct contains itself, including through lists and optional types (§5.8). | Keeps the set of field paths finite and record validation simple; can be relaxed later. | keep | keep | keep | Accepted 2026-12-06 |
| 18 | The presence test `x is missing` and `x is not missing` ships in 0.1 (§6.7, §9.4). | Under three-valued logic nothing else can tell a missing field from a present one. Defined on missing, not on error. Needs no new reserved words, since a keyword after an operand was a syntax error before. | none | ship it with 1a | none | Accepted 2026-12-06 |
| 19 | The error code for a record that does not conform is `record_validation`, not `decision_validation` (§8.5, §11). | The spec calls them records everywhere else, and no host is published yet. Loose-mode warnings carry the same code. | none | rename | asked for a decision | Accepted 2026-12-06 |

## Rules added in response to the reviews

These are not among the choices Robert signed off on. They close gaps the reviewers and the Rust spike found, and are proposed with the rest of the review fixes.

| # | Rule | Asked by | Status |
|---|---|---|---|
| R1 | Only a `Bool` expression can match; asking whether another expression matches is `type_mismatch`, never truthiness (§9.8). | Fable P0-2 | Accepted |
| R2 | Keywords are reserved in every letter case, so `AND` can name nothing, while the operators stay lowercase (§4.3). | Fable P1-7 | Accepted |
| R3 | A number literal is not followed by a letter, digit, or `_`, so `1and` and `10m` are not two tokens (§4.4). | Fable P1-3, P1-4 | Accepted |
| R4 | The custom operator alphabet leaves out `+ - * / %` and `$ @ : ?`; `is` cannot be a custom token; custom operators may be non-associative; their types are not optional (§6.5). | Fable P1-3, P1-4; Neon P1-6 | Accepted |
| R5 | Overload selection: exact custom match, then the built-in rule, then an assignable custom definition; a preset disables only the built-in definition of a token (§6.4, §7.5). | Fable P1-3; Astra P1-6 | Accepted |
| R6 | In a derived grammar, a symbol token is never read as a shorter token that has its own level (§6.5). | Fable P1-3 | Accepted |
| R7 | `Date`, `Time`, `DateTime`, and `Duration` are reserved type names (§5.3). | Fable P1-4 | Accepted |
| R8 | String literals exclude every Unicode Cc control character except tab, in the grammar and the prose (§4.4). | Neon P0-1; Fable P2-1; Astra P2 | Accepted |
| R9 | Text, and record strings, that are not sequences of Unicode scalar values are rejected (§4.1, §8.2). | Astra P2; Fable P1-6 | Accepted |
| R10 | The order of checks places decoding, length, depth against syntax, and literal ranges exactly, with depth defined for text that is cut short (§6.6, §7.7). | Astra P1-1; Fable P1-5; Neon P1-5 | Accepted |
| R11 | Record numbers: an `Int` is any integral number in range, so `5.0` conforms; a `Float` is the nearest binary64; an infinite value does not conform; an `Int` passed as `Float` is converted (§8.2, §9.5). | Astra P1-2; Fable P1-6; Neon P2-10 | Accepted |
| R12 | A function or custom operator receives only values of its declared types: custom-type arguments are validated, and list element optionality is kept in static types (§7.1, §7.2, §9.5, §9.6). | Astra P1-3; Neon P1-6 | Accepted |
| R13 | A struct whose required field failed validation is missing when referenced as a whole; its other fields keep their values (§8.5, §9.2). | Astra P1-4 | Accepted |
| R14 | `oneOf`, `const`, and `unique` use one data equality, defined for nulls, lists, and structs (§5.6). | Astra P1-5; Neon P1-6; Fable P2-9 | Accepted |
| R15 | The default record validation mode is loose, as every host has it today; a loose-mode warning carries `record_validation` (§8.5). Fable suggested strict as the default instead. | Fable P1-8 | Accepted |
| R16 | SQL targets emit a function only when the developer has configured it for SQL, which asserts stated equivalence conditions; string equality and containment also compare by scalar value; `Str` fields map to text columns; each target runs the eval corpus (§10). | Astra P1-7, P1-8; Fable P2-4, P2-5 | Accepted |
| R17 | A schema is validated against a fixed set of custom types, and is not reported valid before that set is fixed (§5.7). | Neon P0-2; Astra P2 | Accepted |
| R18 | A group, list literal, or argument list covers only the text between its brackets, so `f()` adds no depth; the right operand of `in` may be a parenthesized list literal (§6.6, §7.3). | Rust spike (PR #28) | Accepted |
| R19 | Implementation limits: at least 32 levels of nested `List[...]` types and list literals in schema text, I-Regexp quantifier bounds up to 1,000, and a host may refuse configured limits above 1,000 levels or 1,000,000 octets (§5.11, §6.6). | Rust spike (PR #28) | Accepted |
| R20 | `not` has no associativity and repeats freely; the non-chaining rule covers infix and postfix operators; the presence tests do not count in the registration conflict rule, so custom infix operators at binding power 40 stay valid; a custom token registered twice must keep one binding power and associativity (§6.3, §6.4, §6.5). | Neon re-check P1; Astra re-check P1-1; Fable re-check P2-1, P2-2 | Accepted |
| R21 | A list element that conforms to more than one member of a union takes its value under the first member in the order written, in records and at function arguments, so `List[Int\|Float]` keeps integers exact and `List[Float\|Int]` rounds them (§8.2, §9.5). | Astra re-check P1-2 | Accepted |
| R22 | A corpus run fixes the SQL configuration: leaf fields map to columns, struct and list fields have none, and no function is configured for SQL. Cases marked `sql: "unsupported"`, and every `reject` case, must fail to compile; a host that cannot load a file's schema fails that file (§10.5). | Astra re-check P1-3 | Accepted |
| R23 | A function configured for SQL must never raise an error for argument values that conforming records can supply, and returns NULL where the in-process implementation fails, so one failing row cannot abort the rows owed for the others (§10.4). | Astra re-check P1-4 | Accepted |

## Rules added in version 0.2

R24 to R29 came from the reviews of the Rust core (PR #29), where the reference implementation and its reviewers found places the text did not decide, and R30 and R31 from the reviews of PR #36, which let the bindings register custom operators. Each was decided in SPEC.md, with corpus cases, before the core was held to it. Following Robert's rule for this specification, each takes the reviewers' consensus.

| # | Rule | Asked by | Status |
|---|---|---|---|
| R24 | A `pattern` is rejected exactly when it breaks one of four limits computed from its text: a range quantifier bound over 1,000, groups nested over 32 deep, nested range quantifier counts multiplying past 1,000 (RE2's rule), or a cost over 10,000, with the cost of each kind of atom and class item stated; every other I-Regexp is accepted. This rejects patterns 0.1 required processors to accept, such as `(a{100}){100}` (§5.11). | Astra P1 (PR #29); Fable P1-1, P1-2 | Accepted, reviewer consensus |
| R25 | The operand of a presence test may be a field reference or function call in parentheses (§6.7). | Rust core; Astra; Fable | Accepted, reviewer consensus |
| R26 | An expression whose result type is a custom type based on `Bool` cannot match; `flag and true` can (§9.8). | Rust core; Astra; Fable | Accepted, reviewer consensus |
| R27 | Whitespace inside a group, list literal, or argument list is at that nesting depth, so `f( )` adds a level where `f()` does not (§6.6). | Astra P1 | Accepted, reviewer consensus |
| R28 | A host may refuse a configured maximum depth or length above the largest it supports, which must be at least the default and should be at least 1,000 levels and 1,000,000 octets (§6.6). The Rust core's WebAssembly builds support depth 250. | Fable P1-3 | Accepted, reviewer consensus |
| R29 | `Float` has one zero, positive zero: `-0.0`, `-0`, and `-1e-400` in a record or as a literal are 0.0, and a function's or custom operator's negative zero result becomes 0.0 (§4.4, §8.2, §9.5, §9.6). JSON readers, Python's `json`, and SQL `numeric` already lose the sign, and §9.4 and §5.6 already call the two zeros equal. | Fable and Neon (PR #29) | Accepted, reviewer consensus |
| R30 | A host may bound the number of distinct binding powers in an engine's operator set, n of §6.5, which counts the built-in 10, 20, 30, and 40 under every preset, and refuse an operator set beyond it with a host-defined code. The bound must be at least 8, and every operator set a host accepts must support the default maximum depth of 100 (§6.6). A parser with one function per precedence level needs stack for each level at every level of nesting, so no host with finite stack could promise the default depth for any number of levels; the Rust core's WebAssembly builds support 19, and 8 when the Go host runs them in wazero's interpreter. | Astra P1, Fable, Neon (PR #36) | Accepted, reviewer consensus |
| R31 | Exporting the schema that an export denotes, with the same custom types, gives the same text, so an export is stable; the export still denotes a schema with the same fields, structs, types, constraints, and functions (§5.10). | Fable P1-2, Neon P1 (PR #36) | Accepted, reviewer consensus |

## Consequences

- README, DEVELOPMENT.md, the conformance README, and the language guides in `docs/` point to SPEC.md as the source of truth. The guides explain; where they disagree with SPEC.md, SPEC.md governs.
- The corpus gains schema cases, custom operator cases, missing-value, numeric, string, and test-function eval cases, and cases for every choice above. The `xfail` field is a map from host, or host and SQL target, to reason.
- Python's errors carry classes, not codes, so its runner cannot tell `syntax` from `unknown_field`: both are `RuleParseError`. SPEC.md §11 requires a readable code; until Python has one, its passes on those cases are weaker than the other hosts'.
- No host reports outcomes yet (§9.7), so the corpus's `unknown` and `error` lists are checked by no runner. They are there for the first host that does.
- Text that JSON cannot carry, an unpaired surrogate or bytes that are not UTF-8, lives in `parse/non-scalar.json` and `eval/non-scalar.json` as UTF-16 code units and UTF-8 bytes, so every other corpus file loads with Go's and Rust's standard JSON libraries.
- The Go and TypeScript hosts, written against the corpus, now carry `xfail` markers for the choices above and for bugs the new cases found, such as `not internal` failing to parse in all three hosts and the Postgres target binding `contains` parameters in the wrong order.

## Open Questions

- The Rust implementation: its scope, how the other hosts relate to it, and when it becomes the reference. Answered by [ADR 008](008-the-rust-core-is-the-reference-implementation.md).
- Whether rule sets and match modes enter the specification (SPEC.md §15.2).
- Aggregates, which ADR 005 lists as a non-goal (SPEC.md §15.3).
