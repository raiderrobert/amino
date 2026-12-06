# ADR 007: The Specification Is Normative

**Date**: 2026-12-06
**Status**: Accepted
**Supersedes**: ADR 002 decision 3 and its consequence "Python correctness is the specification for all other implementations"; the sentence in ADR 005 requirement 5 that makes Python the reference implementation; the rule in `spec/conformance/README.md` that disagreements between Python and the corpus are decided case by case.

## Context

Amino has three hosts, Python, Go, and TypeScript, and they are meant to accept the same expressions, reject the same ones with the same error codes, and return the same records. Until now, what "the same" meant was split between three sources that did not agree:

- **ADR 002 decision 3** made Python the reference implementation: "Python correctness is the specification for all other implementations." ADR 005 repeated it.
- **The grammars were incomplete.** `amino.abnf`, an ABNF grammar of the schema language, was added in 600ea57 (September 2025). It was deleted in 3881842 (February 2026), when the PEG grammars were moved out of `docs/plans/2026-02-19-rewrite-design.md` into their own files, and nothing replaced it. The PEG grammar for expressions, now `spec/grammar/rules.peg`, was schematic: its core rule was `expr <- atom (op atom)*`, and it said operator parsing "is driven by the Pratt parser's dynamic operator table, implemented in python/amino/rules/parser.py".
- **The corpus had no tie-breaker.** `spec/conformance/README.md` said that when Python and the corpus disagree, "it is decided case by case which" is wrong.

So the answer to "what does this expression mean?" was, in the end, whatever Python's parser did. The Go and TypeScript hosts were written against the corpus and enforce rules Python does not, which made Python's authority a fiction in some places and binding in others. The corpus could only describe a disagreement when exactly one host had it.

Robert's direction, 2026-12-06: the spec is the target, outside any programming language, with compliance checked against the grammar. A PEG grammar is acceptable; ABNF is not required. Rust should become the reference implementation, and the specification outranks it.

## Decisions

### 1. `spec/` is normative

The specification is [`spec/SPEC.md`](../../spec/SPEC.md), the grammars in `spec/grammar/`, and the corpus in `spec/conformance/`. Every implementation conforms to it. SPEC.md defines conformance per role (schema processor, expression validator, evaluator, SQL target), the error codes, typing, evaluation including missing values, and what a SQL target must preserve.

**Why**: an implementation can be wrong, and a team porting Amino to a new language needs something to read other than another implementation's source.

### 2. The grammars are complete PEG, and ABNF is not restored

`spec/grammar/schema.peg` and `spec/grammar/rules.peg` are complete and normative. `rules.peg` is the full expression grammar for the standard operator set, built as one rule per precedence level from the table in SPEC.md §6.3. SPEC.md §6.4 and §6.5 say how presets and custom operators change it: presets do not; custom operators add or extend levels by a stated construction.

The ABNF grammar is not brought back, even as an appendix. Nothing in this change was written in ABNF, so there was nothing to keep.

**Why PEG**: ordered choice and lookahead express keyword boundaries (`not` versus `nothing`, `not in` versus `not internal`) and reserved words directly. ABNF cannot say "a name that is not a reserved word" without a side rule. PEG is also how the schema grammar was already written, and how the hosts' parsers behave.

### 3. Conformance is checked mechanically

`scripts/check_grammar.py` builds parsers from both grammars with a pinned PEG library (`pe` 0.6.0, locked in `scripts/check_grammar.py.lock`) and runs every corpus case against them. Accepted texts must parse. Texts rejected with `syntax` or `schema_parse` must not. Cases rejected for reasons outside the grammar are marked `"semantic": true`, and must parse. `just check-spec` runs it, and `just test` runs it before the host suites.

Each host's conformance runner runs the corpus against that host. A case records an expected failure per host in an `xfail` map, so a case can describe a disagreement that several hosts share.

### 4. No implementation decides behavior

When an implementation and the specification disagree, the implementation has a bug or the specification has a gap. If the specification is silent or ambiguous, it is changed first, with corpus cases. Otherwise the implementation records an `xfail` with a reason and is fixed. A corpus case is never changed to match a host unless SPEC.md changes in the same pull request.

### 5. A reference implementation has no authority

A reference implementation is a host the project keeps complete and current as a working example. It conforms to the specification like any other host and does not decide behavior.

Python is the reference implementation today. A Rust implementation is planned to replace it as the reference. The Rust work is future work with its own ADR; this decision only fixes its standing: when it exists, the specification outranks it as it outranks Python now.

### 6. Language changes start in the specification

A change to what the language accepts or means lands in this order: SPEC.md, the grammars if the syntax changes, corpus cases with `xfail` markers for each host that lacks the change, then each host. SPEC.md §15 lists the open issues from the playground and the CI budget domain, so the next language changes have a place to start.

## Choices recorded in version 0.1

Writing a complete specification meant deciding questions the old documents left open or answered differently. Each choice below is in SPEC.md. Where the corpus can express it, it has cases, marked as expected failures on every host that disagrees. Each can be reversed by changing SPEC.md and the cases.

| # | Choice | Alternative | Hosts today |
|---|---|---|---|
| 1 | Missing values use three-valued logic, as SQL does (§9.2, §9.3). An evaluation error also counts as unknown. | Make comparisons on optional fields a type error for SQL targets (ADR 005 open question). | All three turn a missing value into an error that `and` and `or` absorb as false, so `not (missing = 1 and true)` matches. |
| 2 | `x in []` is false and `x not in []` is true for every `x`, including unknown (§9.4). | Unknown when `x` is unknown. | All three: false for missing `x`. SQL targets already render the constants. |
| 3 | A prefix operator is never the operand of a tighter operator: `active = not done` is a syntax error (§6.3). | Allow it, as a Pratt parser does. | All three accept it. |
| 4 | Comparisons are left-associative: `a = b = c` is `(a = b) = c`, as the old docs said (§6.3). | Make chained comparisons a syntax error. | All three agree. |
| 5 | Reserved words are the same in both languages and under every preset: `and contains false in not or true struct List` (§4.3). Disabled built-in operators stay in the grammar and are rejected with `unknown_operator` (§6.4). | Reserve only the enabled operators. | Go and TypeScript report `unknown_field` for a reserved word used as an operand. Schemas in all three accept `in: Int`. |
| 6 | No whitespace between a function name and `(` or around `.` in a field path, following ADR 003 decision 4 (§6.2). | Allow whitespace there. | All three accept `lower (name)` and `meta . tier`. |
| 7 | Commas are required between list elements and between constraints (§4.4, §5.6). | Optional commas. | All three accept both without commas. |
| 8 | One declaration per line in a schema (§5.1). | Any number per line. | All three accept several. |
| 9 | List element types are full types: `List[Int?]`, `List[List[Int]]`, spaces around `\|`, as ADR 004 shows (§5.3). | Type names only. | All three accept type names only. |
| 10 | Constraint strings are single-quoted, like expression strings (§4.4). | Also allow double quotes, as the old docs and ADR 004 showed. | All three already reject double quotes; the docs were wrong and are fixed. |
| 11 | Constraint keys are a closed set, checked against the field type; `format` and `exactItems` are gone; `pattern` is an I-Regexp (RFC 9485) (§5.6). | Accept any key, as today. | All three accept any key and their own regex dialect. |
| 12 | New error code `length_exceeded`. Defaults: 10,000 UTF-8 octets and nesting depth 100, with depth defined on the text (§6.6). | Report length as `syntax`, as Go and TypeScript do. | Python has no limits; Go and TypeScript count depth by parser recursion. |
| 13 | Syntax errors are reported before semantic ones, and semantic errors in post-order (§7.7). | Report the first error the parser meets. | Go and TypeScript report `unknown_field` before a later syntax error. |
| 14 | Strings compare by Unicode scalar value, everywhere including SQL (§9.4, §10.3). | Follow the database collation. | TypeScript compares UTF-16 code units; the Postgres target uses the column collation. |
| 15 | Loose record validation makes only the innermost non-conforming field path missing (§8.5). | Drop the whole top-level field. | None of the hosts validates struct fields. |
| 16 | An expression whose result is a list or struct is rejected (§7.6). Function arguments widen `Int` to `Float` only (§7.2). Optional parameters come last (§5.8). | Accept list roots; any numeric argument. | All three accept list roots; Go accepts `Float` for `Int` parameters. |
| 17 | Field, function, and struct names share one namespace; a struct cannot be named like a primitive; a struct cannot contain itself through a list (§5.8). | Separate namespaces; cycles through lists allowed. | Go already uses one namespace. All three accept the other two. |

## Consequences

- README, DEVELOPMENT.md, the conformance README, and the language guides in `docs/` point to SPEC.md as the source of truth. The guides explain; where they disagree with SPEC.md, SPEC.md governs.
- The corpus gains schema cases, a file of missing-value cases, and cases for every choice above. The `xfail` field becomes a map from host to reason.
- Python's errors carry classes, not codes, so its runner cannot tell `syntax` from `unknown_field`: both are `RuleParseError`. SPEC.md §11 requires a readable code; until Python has one, its passes on those cases are weaker than the other hosts'.
- The Go and TypeScript hosts, written against the corpus, now carry `xfail` markers for the first time, for the choices above and for bugs the new cases found (`not internal` fails to parse in all three hosts).

## Open Questions

- The Rust implementation: its scope, how the other hosts relate to it, and when it becomes the reference. To be recorded in its own ADR.
- Whether the corpus should describe custom operators by signature, so the derived grammars of SPEC.md §6.5 can be checked too. This depends on SPEC.md §15 issue 16.
