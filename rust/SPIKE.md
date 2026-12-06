# Spike: a Rust core for Amino

**Date**: 2026-12-06, size work added the same day
**Branch**: `rroskam/amino-rust-spike`, based on the spec PR #27 at `10d76cf`

The question was whether Amino should have one Rust core, held to `spec/`, with TypeScript and Python SDKs built on top of it (WebAssembly for the browser and Node, a native extension for Python). The answer from this spike is yes. The core passes the whole conformance corpus, both wrappers return identical answers, and validating an expression is 4 to 13 times faster than in the current hosts. The cost is size in the browser. After the size work below, the validator-only WebAssembly build is 30 KB gzipped with its JavaScript, against 7.5 KB for the TypeScript host; it was 56 KB.

## What was built

- `rust/amino-core`: schema processor, expression validator, and evaluator, written against SPEC.md and the PEG grammars. No FFI dependencies. About 3,500 lines.
- `rust/amino-wasm`: wasm-bindgen bindings in three builds, `full` (for Node), `browser` (evaluation, with `pattern` matched by the browser's RegExp), and `validator`, plus a thin TypeScript wrapper in `js/` with an entry point for each.
- `rust/amino-py`: PyO3 bindings built with maturin as one abi3 wheel for Python 3.10 and later, plus a thin Python wrapper (`amino_rs`).
- `rust/bench`: the cross-wrapper comparison and the benchmarks against the current hosts.

None of the existing hosts or the spec were changed.

## Shrinking the WebAssembly builds

Robert asked for the size work before deciding on the browser. The validator build went from 53.9 KB to 28.0 KB gzipped, and evaluation in the browser from 192.9 KB to 63.1 KB, by matching `pattern` with the browser's RegExp instead of bundling the regex crate. The answers did not change: the corpus is identical across the core, all three WebAssembly builds, and the Python wrapper, and so are 5,312 generated inputs, which now include records checked against eight `pattern` constraints.

Size of the `.wasm` file after each step. The TypeScript host is 7.5 KB gzipped and 6.8 KB brotli, JavaScript included.

| Validator build | gzip | brotli |
|---|---:|---:|
| Before | 53.9 KB | 47.5 KB |
| 1. Float range check on the digits, without the correctly rounded parser | 39.6 KB | 34.2 KB |
| 2. Nightly `build-std` with `panic=immediate-abort` | 32.1 KB | 28.2 KB |
| 3. Sorted vectors instead of hash maps | 30.0 KB | 26.4 KB |
| 4. talc allocator instead of dlmalloc | 28.3 KB | 25.0 KB |
| 5. `wasm-opt --converge` | 28.0 KB | 24.8 KB |
| Steps 1, 3, 4, and 5 on stable Rust, without step 2 | 34.8 KB | 30.4 KB |

With its JavaScript glue and wrapper (2.2 KB gzipped, 1.9 KB brotli), the validator is 30.2 KB gzipped and 26.7 KB brotli: 4 times the TypeScript host, down from 7.5 times. On stable Rust it would be 37 KB.

| Builds with evaluation | gzip | brotli |
|---|---:|---:|
| Before: one build, regex crate bundled | 192.9 KB | 161.2 KB |
| `full`, for Node: steps 2 to 5, regex crate still bundled | 168.7 KB | 142.2 KB |
| `browser`: steps 2 to 5, and RegExp instead of the regex crate | 63.1 KB | 55.8 KB |
| `browser` on stable Rust | 71.0 KB | 62.5 KB |

The `browser` build's JavaScript adds 2.8 KB gzipped, for 65.9 KB in all.

What each step costs:

- **Float range check on the digits.** A float literal must round to a finite value (§4.4). The check now compares the integer digits with 2^1024 − 2^970, the smallest magnitude that rounds to infinity, which is exact; a test compares it with the correctly rounded parser at the boundary. The validator build never reads a float literal's value, so it keeps only an approximate one and drops the parser and its tables. Builds that evaluate still parse floats exactly. No behavior difference, stable Rust, and the largest single saving.
- **Nightly `build-std` with `panic=immediate-abort`.** Rebuilds the standard library without panic messages or the formatting they pull in. Answers do not change; a panic, which would be a bug, now traps without a message. It needs a nightly toolchain with `rust-src`, for the WebAssembly builds only: the core, the Python wheel, and the tests stay on stable. The flags (`-Zbuild-std`, `-Cpanic=immediate-abort`) are unstable, so CI should pin a nightly date. Calls get about 20 percent slower, because the standard library is then built for size too: 0.84 µs per keystroke against 0.69 µs on stable, measured on the raw bindings, and still far below the TypeScript host's 6.2 µs. `-Zlocation-detail=none` and `-Zfmt-debug=none` saved 130 bytes more, but `fmt-debug=none` silently blanks any `{:?}` output, so I left both out.
- **Sorted vectors instead of hash maps.** Name lookups in the schema use binary search instead of a hash table. Same answers, no measurable speed change (schemas are small), stable Rust.
- **talc allocator.** A maintained allocator, smaller than Rust's default for WebAssembly. One WebAssembly-only dependency. lol_alloc saved 0.6 KB more, but its free list is linear-time, so I kept talc.
- **RegExp in the browser build.** The I-Regexp checker now writes each pattern either for the regex crate or for ECMAScript (RFC 9485 §5.3: `.` becomes `[^\n\r]`, the pattern is anchored, and RegExp gets the `u` flag). The browser build calls RegExp through a ten-line import that caches compiled patterns. The costs:
  - RegExp backtracks, so a pathological pattern such as `(a|a)*b` can take exponential time on a crafted value. Schemas are trusted and values are not, so the `browser` build must not evaluate untrusted records on a server. Node services use `full`, which keeps the regex crate's linear-time matcher, as §12 recommends.
  - The two engines can disagree on characters added in recent Unicode versions, when the browser's Unicode tables are older or newer than the regex crate's. The generated inputs include characters from Unicode 15 and 16 and found no difference in Node 26; older browsers may differ.
  - So that every build accepts the same schemas, the core now rejects a pattern whose expansion cost is over 10,000 with `schema_validation`. Each `\p` or `\P` escape costs 100, `.` costs 2, a class costs 2 plus its items, other atoms cost 1, and quantifiers multiply. Before, the regex crate refused some patterns, such as `\p{L}{1000}`, that RegExp accepts. A test checks that every kind of pattern at the limit compiles with the regex crate. RFC 9485 §8 allows such limits; the spec should name one (gap 11 below).
- **Not done.** The `browser` build still parses records as JSON with `serde_json`; a smaller parser, or passing records in a binary form, would save an estimated 10 to 15 KB gzipped. Removing `format!` from error messages would save about 1.3 KB.

Loading cost: in Node, the first WebAssembly module a process initializes takes about 13 ms whatever its size; later ones take under 1 ms, and compiling the validator module alone takes about 0.5 ms. The TypeScript host imports in about 1 ms.

My recommendation for the browser: ship the `validator` build, built with nightly, for the expression composer. It is 30 KB gzipped, 4 times the TypeScript host's size, about 6 times faster per keystroke, and gives the same answers as the server because it is the same code. Offer the `browser` build (66 KB) to apps that evaluate records in the browser, and keep `full` for Node. If a nightly toolchain in CI is not acceptable, the stable validator is 37 KB.

## Parser: hand-written, tied to the grammar by a test oracle

The parsers are recursive descent, one function per PEG rule, named after the rule. A test reads `spec/grammar/rules.peg` and `schema.peg`, translates them mechanically into pest syntax, runs them on pest's grammar VM, and requires the hand-written parsers to agree with it. On every `cargo test` they agree on all corpus texts plus 200,000 generated ones (corpus texts with random edits, and random token sequences). A planted one-line bug, dropping `!id_cont` from `NOT_IN`, made the test fail.

Why not pest (or another PEG generator) at runtime:

1. **Derived grammars.** SPEC.md §6.5 builds a new grammar per engine from its operator table. pest compiles grammars at build time. The hand-written parser takes a table of precedence levels (`derive_levels` turns the §6.3 table into them) and implements `level_k` once, so custom operators need no grammar generation.
2. **Depth before syntax.** §7.7 reports `depth_exceeded` for the viable prefix before `syntax`, with depth defined on the text. The parser tracks depth as it consumes tokens and stops at the first token deeper than the limit. pest only has a global recursion counter.
3. **Errors and literals.** Out-of-range literals are well formed but reported as `syntax`, and messages need positions. Both are simple in a hand-written parser.
4. **Size and speed.** No intermediate parse tree; one pass.

The oracle gives the main thing pest would have given, which is confidence that the parser is the grammar, without the runtime costs.

## Conformance

All 199 cases pass. The corpus has no `rust` entries in its `xfail` maps.

| File | Cases | Rust | Python host | Go host | TypeScript host |
|---|---:|---:|---:|---:|---:|
| `schema/basic.json` | 45 | 45 | 30 | 32 | 32 |
| `parse/minimal-preset.json` | 7 | 7 | 7 | 7 | 7 |
| `parse/standard.json` | 83 | 83 | 56 | 71 | 70 |
| `eval/basic.json` | 35 | 35 | 35 | 35 | 35 |
| `eval/missing.json` | 16 | 16 | 13 | 13 | 13 |
| `eval/strings.json` | 6 | 6 | 6 | 6 | 4 |
| `eval/validation.json` | 7 | 7 | 4 | 6 | 6 |
| **Total** | **199** | **199** | **151** | **170** | **167** |

Host columns count cases without an `xfail` entry for that host.

`tests/semantics.rs` adds cases the corpus cannot express yet: Appendix A end to end (including its depth of 3), nesting depth for groups, lists, argument lists and `not`, the order of checks, function calls under §9.5, strict and loose record validation, and constraint validation.

## Both wrappers give identical answers

The core's test, the WebAssembly wrapper (Node), and the Python wrapper each write every corpus outcome (code, message, offset, result type, or matched ids) as JSON lines. All 199 are identical across the core, the `full` and `browser` builds, and the Python wrapper; the `validator` build matches on the 135 schema and parse cases. A generated set of 5,312 inputs (corpus expressions, 5,000 random edits of them, boundary inputs such as astral characters, lone surrogates, and out-of-range numbers, and 500 messy records, including values for eight `pattern` constraints) is also identical across `full`, `browser`, and Python, both for `filter(records)` and for records loaded once.

Making them identical took two decisions at the boundary:

- **Lone surrogates.** A JavaScript string or a Python `str` can hold a lone surrogate, which is not a Unicode scalar value. wasm-bindgen silently replaces it with U+FFFD, so without a check the browser would validate a different text than the user typed. Both wrappers reject such text with `syntax` (or `schema_parse` for a schema).
- **Offsets** count Unicode scalar values in both wrappers. JavaScript editors index by UTF-16 code unit, so a browser SDK would convert at its edge.

Python's `bool` is checked before `int`, since §8.1 says a native boolean is not a number.

## Numbers

Apple silicon (arm64), macOS, Node 26.8.1, Python 3.15.2, rustc 1.100.1. "Keystroke" means validating every prefix of every corpus expression in `parse/standard.json` and `eval/basic.json`, as a user typing them: 1,806 calls. Raw results are in `rust/bench/results/`.

### Size (browser)

After the size work above:

| Artifact | Raw | gzip -9 | brotli -q 11 |
|---|---:|---:|---:|
| TypeScript host, bundled and minified | 24.2 KB | 7.5 KB | 6.8 KB |
| WebAssembly, `validator` build | 61.8 KB | 28.0 KB | 24.8 KB |
| plus JS glue and wrapper | 4.8 KB | 2.2 KB | 1.9 KB |
| WebAssembly, `browser` build (evaluation, RegExp) | 124.4 KB | 63.1 KB | 55.8 KB |
| plus JS glue and wrapper | 7.5 KB | 2.8 KB | 2.5 KB |
| WebAssembly, `full` build (evaluation, regex crate; for Node) | 399.8 KB | 168.7 KB | 142.2 KB |
| plus JS glue and wrapper | 7.3 KB | 2.7 KB | 2.4 KB |

### Speed against the TypeScript host (Node)

The WebAssembly columns are the nightly builds after the size work.

| | TypeScript host | `validator` build | `full` build |
|---|---:|---:|---:|
| Keystroke, mean | 6.2 µs | 0.94 µs | 1.0 µs |
| Keystroke, p99 | 27.1 µs | 2.1 µs | 2.3 µs |
| Whole expression, mean | 3.9 µs | 0.94 µs | 0.96 µs |
| 10,000-octet expression | 6.5 µs | 26.7 µs | 24.8 µs |
| Expression nested 100 deep | 99.6 µs | 11.7 µs | 12.1 µs |
| Engine construction | 6.4 µs | 8.9 µs | 9.5 µs |
| Eval corpus, per record and expression | 1.6 µs | | 2.4 µs |
| One rule over 1,200 records | 1.0 ms | | 3.2 ms |
| Same, records loaded once | | | 0.10 ms (loading: 3.6 ms) |
| Loading 1,200 records with two `pattern` fields | | | 1.9 ms (`browser` build: 2.2 ms) |

Validation, the browser's job, is 4 to 7 times faster. The TypeScript host throws and catches an exception for every rejected prefix, which is most of them. The 10,000-octet case is slower through WebAssembly because the glue copies the string into WebAssembly memory one character at a time in JavaScript. Evaluation passing records in as JSON is slower than the TypeScript host because every call stringifies and re-parses the records; loading records once makes evaluation 10 times faster than the host. Before the size work, the same build took 0.88 µs per keystroke and 2.55 ms for the 1,200 records; most of the difference is the standard library built for size.

### Speed against the Python host

| | Python host | Rust via PyO3 |
|---|---:|---:|
| Keystroke, mean | 6.6 µs | 0.69 µs |
| Keystroke, p99 | 22.1 µs | 1.46 µs |
| Whole expression, mean | 9.9 µs | 0.74 µs |
| 10,000-octet expression | 10.7 µs | 4.8 µs |
| Expression nested 100 deep | 194 µs | 12.1 µs |
| Engine construction | 41.3 µs | 4.1 µs |
| Eval corpus, per record and expression | 2.0 µs | 0.86 µs |
| One rule over 1,200 records | 2.8 ms | 1.2 ms |
| Same, records loaded once | | 0.065 ms (loading: 1.2 ms) |

The Python host also does less: it skips most type checks and limits, so the gap on equal work is larger than shown. Converting Python dicts to the core's record model is about 40 percent of the cost of `filter`; with records loaded once, evaluation is 40 times faster than the host.

For reference, the core called directly from Rust takes 0.29 µs per keystroke and 0.75 ms for the 1,200-record filter (0.066 ms preloaded).

## Where the spec is ambiguous or has gaps

The core follows the spec text as written. These came up while implementing it. None changes a corpus result.

1. **Control characters in strings.** §4.4 says a string cannot contain a control character other than tab, but `str_char <- !"'" [\t -\U0010FFFF]` admits DEL (U+007F) and the C1 controls (U+0080 to U+009F). §2.2 makes the grammar govern, so the core accepts them. One of the two should change.
2. **Where literal range errors go in §7.7.** §4.4 reports an out-of-range literal as `syntax`, but §7.7 step 2 reports `syntax` only for text that is not well formed, and step 3 does not mention literals. So `missing = 9223372036854775808` could be `syntax` or `unknown_field`. The core reports `syntax`, after depth and well-formedness, before step 3. Step 2 should say so.
3. **"Viable prefix" is defined on the language,** which is costly to compute in general, and the nesting depth of a position is defined only through parse-tree constructs. The core reports `depth_exceeded` at the first token it consumes deeper than the limit. For `rules.peg` that is the same thing, because every partial parse can be completed, but the spec could define the check that way.
4. **Depth of argument lists.** "Function call argument lists" do not say whether the parentheses belong to the list, or whether `f()` adds a level. The core follows the `arguments` rule: the parentheses are outside, and an empty call adds nothing. No corpus case covers it.
5. **`x in ([1, 2])`.** §7.3 requires the right operand of `in` to be a list literal, and §6.2 says parentheses change only grouping. The core accepts a parenthesized list.
6. **`oneOf` and `const` on a `Float` field.** "Literals of the field's base type" read strictly rejects `ratio: Float {oneOf: [1, 2]}`, while `min: 1` is fine on the same field. The core is strict. Probably not intended.
7. **`unique` and nulls.** Under §9.4 two nulls are not equal (the comparison is unknown), so the core ignores nulls when checking `unique`.
8. **Integers in `Float` fields, and `5.0` in `Int` fields.** §5.3 says `Float` values are binary64, but §8.2 accepts any finite number, so whether 2^53+1 keeps its exact value is open. The core rounds to binary64, which is all a JavaScript host can do. `5.0` conforms to `Int` under §8.2; a corpus case would catch hosts that disagree.
9. **Strings that are not scalar values.** §4.1 covers bytes, but JavaScript and Python hand over strings that can hold lone surrogates. The spec should say they are rejected with `syntax` or `schema_parse`, and what happens to such a string inside a record (the wrappers raise `config` today).
10. **`?` on list element types in §7.2.** Assignability ignores it, so a `List[Int?]` field can be passed to a `List[Int]` parameter. Also, any `Str` is assignable to a parameter of custom type `email`, because their base types match. Both follow the text; both may surprise.
11. **Host limits with no error code.** A recursive parser needs a bound. The core caps nested `List[...]` types and list literals in schema text at 64 (reported as `schema_parse`), caps the configurable maximum depth at 1,000 (a `config` error above that), and rejects `pattern`s whose expansion cost is over 10,000 (reported as `schema_validation`; without that limit the regex crate refuses some patterns RegExp accepts, so builds would disagree). The spec allows none of these explicitly; a portable `pattern` limit belongs in §5.6. Registration errors for custom types and unknown preset tokens also have no code in §11; the core uses `config`, which §11's last paragraph allows.
12. **Letters right after a number.** `score > 5and active` is well formed under `rules.peg`, because `s` matches nothing between `5` and `and`. The core accepts it. The decision below makes it an error.

## What the open choices would change

### ADR 007, choices 1 to 17

| # | Choice | Where it lives in the core | Cost to reverse |
|---|---|---|---|
| 1 | Three-valued logic for missing values | `eval.rs`, `And`/`Or`/`Not` | Small. The alternative is a checker rule for SQL targets. |
| 2 | `x in []` false, `x not in []` true for every `x` | `eval.rs`, `In` | One line. |
| 3 | A prefix operator is never the operand of a tighter one | Falls out of the level parser | Large: needs Pratt-style operand parsing and changes §6.5. |
| 4 | Comparisons are left-associative | `ops.rs`, fixity of level 40 | Small: see decision 1 below. |
| 5 | One reserved word list for both languages and every preset | `lex.rs` `RESERVED`; presets checked in `check.rs` | Medium: per-engine reserved words. |
| 6 | No space before `(` or around `.` | `parse.rs` `operand` and `field_rest` | Small. |
| 7 | Commas required | `lex.rs` `list_body`, schema `constraints` | Small. |
| 8 | One declaration per line | `schema/parse.rs` `schema` | Small. |
| 9 | Full types inside `List[...]` | `schema/parse.rs` `type_expr` | Small. |
| 10 | Single-quoted constraint strings | Shared `element` rule | None. |
| 11 | Closed constraint keys, `pattern` is I-Regexp | `schema/mod.rs`, `iregexp.rs` (430 lines, with tests) | Matching needs the regex crate (most of the `full` build) or the host's RegExp (the `browser` build). |
| 12 | `length_exceeded`; depth defined on the text | `parse.rs`, `lex.rs` | Small. |
| 13 | Syntax before semantic errors, semantic in post-order | Parse, then check | Small. |
| 14 | Strings compare by scalar value | Free in Rust (UTF-8 byte order) | None. |
| 15 | Loose validation drops only the innermost field | `record.rs` | Small. |
| 16 | No list or struct results; `Int` widens to `Float` only; optional parameters last | `check.rs`, `schema/mod.rs` | Small. |
| 17 | One namespace; no structs named like primitives; no cycles through lists | `schema/mod.rs` | Small. |

### The decisions accepted after review (PR #27 is being updated)

The core follows the old text. Each change is contained:

1. **Chained comparisons become a syntax error.** Add a non-associative fixity (`level_k1 (s op_k s level_k1)?`) and use it for binding power 40. Two parse cases and one eval case (`score > 1 = true`) flip. §6.5's construction needs the same form.
2. **An evaluation error never counts as a match and must be reported.** Today an error is unknown, counted in an unused counter. Evaluation needs a fourth state that `not` cannot turn into a match, and `filter` needs to return errors per record. This is the largest of the five, mostly in the wrapper APIs.
3. **Presence test, `x is missing`.** New reserved words, one grammar rule, a checker rule (the operand is a field path), an evaluator node that is never unknown, and `IS NULL` in SQL.
4. **`decision_validation` becomes `record_validation`.** One string in `error.rs` and the TypeScript `Code` type.
5. **Custom-operator symbols exclude arithmetic and sigils; no letters right after a number literal.** The second part is a lookahead after `number` in `lex.rs`, which turns `5and` into a syntax error. The first part belongs to custom operator registration, which the core does not have yet.

## SQL compilation in Rust (not built)

A `sql` module or crate over the checked tree, porting `go/backend` (about 250 lines for two dialects) and fixing the §10.3 items the current targets miss:

- A `Dialect` trait for identifier quoting, placeholder style, `IN` rendering, and `contains`.
- Bound parameters for every literal; column mappings for struct paths; `unsupported` for what §10.4 lists.
- `COLLATE "C"` (or the dialect's byte order) on string comparisons; exact `Int`/`Float` comparison through `numeric` casts in Postgres; constant `FALSE`/`TRUE` for `x in []` and `x not in []`.
- The checker computes static types but does not keep them; SQL needs them per node, so the checked tree would carry them.

About 600 lines plus tests, which run the eval corpus through the existing Docker Postgres and ClickHouse setup. Python would expose it as `rule.to_sql(dialect, columns) -> (sql, params)`. The browser build would leave it out.

## The Go host

Run the core through [wazero](https://wazero.io/) rather than keep a separate implementation. The Go host is 2,700 lines and already fails 29 corpus cases; a separate implementation is the drift ADR 007 is meant to end. wazero is pure Go, so `go get` keeps working without cgo.

It needs a small C-ABI crate (`amino-ffi`: exported `alloc`, `free`, `check`, `compile`, `filter`, with results as bytes), because wasm-bindgen's glue is JavaScript-only. The same crate would serve cgo or other runtimes later. Go functions and custom types become host imports. A WebAssembly instance is single-threaded, so the Go SDK would pool instances.

Measure before committing: per-call overhead (aim for under 2 µs), module compile time at startup, and memory per instance. If SQL compilation moves to Rust, Go gets it the same way; until then `go/backend` can stay.

## Recommendation

Make the Rust core the reference implementation, as planned, with its own ADR. Specifically:

- Keep the hand-written parsers and the grammar oracle; run the oracle in CI next to `just check-spec`.
- Python: replace the internals of the `amino` package with the PyO3 module (`amino._core`), keeping the Python API (match modes and other host APIs stay in Python, per §1.1). One abi3 wheel per platform covers every Python from 3.10.
- TypeScript: build the npm package on the WebAssembly core with three entry points: `validator` for the browser composer (30 KB gzipped, built with nightly), `browser` for apps that evaluate in the browser, and the default for Node.
- Go: prototype wazero with an `amino-ffi` crate and measure.
- Before any SDK ships: custom operator registration (the parser is ready; the checker and evaluator are not), function and custom type registration through the wrappers (the core supports them), schema export (§5.10), and the five decisions above.

## Layout

What exists now, and where it would go:

```
spec/                       normative: SPEC.md, grammar/, conformance/
rust/
  Cargo.toml                workspace
  amino-core/               no FFI; features: eval, regex (regex crate), json (serde_json), later sql
    src/lex.rs              rules shared by both grammars: element, identifier, s, S, ...
    src/schema/parse.rs     schema.peg
    src/schema/mod.rs       §5.6-§5.8 validation, resolved schema
    src/expr/ops.rs         §6.3 table, §6.4 presets, §6.5 levels
    src/expr/parse.rs       rules.peg and derived grammars
    src/expr/check.rs       §7 typing
    src/record.rs           §8 records
    src/eval.rs             §9 evaluation
    tests/conformance.rs    every corpus case
    tests/grammar_oracle.rs spec/grammar/*.peg on pest's VM against the parsers
  amino-wasm/               wasm-bindgen; builds: full, browser, validator
    js/                     TypeScript wrapper: index (full), browser, validator
  amino-py/                 PyO3 abi3, built by maturin; python/amino_rs wrapper
  amino-ffi/                (later) C ABI for wazero and cgo
  bench/                    cross-wrapper comparison, benchmarks, results/
typescript/                 (later) the npm SDK over amino-wasm
python/                     (later) the PyPI SDK `amino` over the PyO3 module
go/                         (later) the Go SDK over amino-ffi through wazero
```

## Running it

From `rust/`, with `just`, a nightly toolchain with `rust-src` and the `wasm32-unknown-unknown` target, `wasm-bindgen-cli` 0.2.130, `wasm-opt` (binaryen), `pnpm`, and `uv`:

```bash
just test          # fmt, clippy, unit tests, corpus, grammar oracle
just conformance   # builds every wrapper; corpus and generated inputs through all of them, compared
just bench         # sizes and speed against the TypeScript and Python hosts; writes bench/results/
```

`AMINO_WASM_TOOLCHAIN` names the nightly toolchain (default `nightly`). `just wasm_toolchain=stable wasm_build_std= wasm_rustflags= build-wasm` builds the WebAssembly on stable instead. On a Mac whose default rustup toolchain is x86_64 (under Rosetta), set `RUSTUP_TOOLCHAIN=stable-aarch64-apple-darwin` and `AMINO_WASM_TOOLCHAIN=nightly-aarch64-apple-darwin` so the Python extension matches the interpreter.
