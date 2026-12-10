# ADR 008: The Rust Core Is the Reference Implementation

**Date**: 2026-12-06
**Status**: Accepted. Robert approved the direction on 2026-12-06: the Rust core becomes the reference implementation, and the browser gets the nightly validator build. Astra, Fable, and Neon reviewed it in PR #29.
**Supersedes**: the sentence in ADR 007 decision 5 that makes Python the reference implementation today.

## Context

[ADR 007](007-the-specification-is-normative.md) made `spec/` normative and left one question open: the Rust implementation, its scope, how the other hosts relate to it, and when it becomes the reference. A spike (draft PR #28) answered it. A Rust core passed the whole conformance corpus, a WebAssembly build and a Python extension built on it gave identical answers, and validating an expression was 4 to 13 times faster than in the current hosts. The cost was size in the browser, which the spike then cut from 56 KB to 30 KB gzipped for a validator-only build.

Today three hosts implement the language separately: Python, Go, and TypeScript. Each carries expected failures for rules the others already meet, and each new rule has to be written three times. The point of a reference implementation is one complete, current implementation of the spec, kept as a working example, and the point of a shared core is that most of the hosts stop being separate. Hosts are still measured against the corpus, not against the core (ADR 006, ADR 007).

## Decisions

### 1. The Rust core is the reference implementation

`rust/amino-core` is Amino's reference implementation for three of the roles of SPEC.md §3.1: schema processor, expression validator, and evaluator. It has no SQL target and no schema export (§5.10) yet, so for those it is not complete, and the Python and Go SQL targets stay where they are until a later decision moves them. It is below the spec, exactly as ADR 007 decision 5 says a reference implementation is: it conforms like any host, has no authority to decide behavior, and records an expected failure in a case's `xfail` map like any host when it falls short (SPEC.md §3.4). It runs every corpus case, and because it reports outcomes (SPEC.md §9.7), it checks each eval case's `unknown` and `error` lists as well as its matches.

Python stops being the reference implementation. It stays a host, with its own expected failures, until its internals move onto the core.

The corpus and the grammar check stay the judge. Once phases 2 to 4 put the other hosts on the core, there is one implementation of the language, and no second host shows where it and the spec part ways. Comparing the bindings with the core on generated inputs tests the bindings, not the language. A behavior that only the core's own tests hold is a gap in the corpus, not a rule the core decided. The matching rule for `Bool`-based custom types (§9.8) was one, until the corpus learned to register custom types (`spec/conformance/eval/custom-types.json`).

**Why**: the core is the only implementation that passes the whole corpus, and the one the other hosts are moving onto.

### 2. The parsers are hand-written and checked against the grammars

The schema and expression parsers are recursive descent, one function per rule of `schema.peg` and `rules.peg`. A test translates both grammar files into pest syntax and runs them on pest's grammar VM. On every corpus text and on generated ones, the expression parser must accept exactly the texts the grammar accepts and, for each, build the same tree: the same operators on the same operands, grouped the same way. The test does the same for the grammar SPEC.md §6.5 derives for the corpus's custom operators and for forty randomly drawn operator sets, with the derivation written from the spec independently of the parser. The schema parser is compared on which texts it accepts.

**Why not a parser generator at runtime**: §6.5 derives a new grammar per engine from its operator table, while generators compile one grammar at build time; and §7.7 reports `depth_exceeded` on text that is cut short, by a depth defined on the text, which a hand-written parser checks as it reads each token and each run of whitespace. The comparison is differential testing: strong evidence that the parser is the grammar, not the proof a generated parser would carry. Planted bugs in associativity and in how a token is classified each made it fail.

### 3. One core, thin bindings, and SDKs on top

| Path | What it is | Builds on |
|---|---|---|
| `rust/amino-core` | Schema processor, expression validator, and evaluator. No bindings; on native targets it uses `stacker`, as rustc does, to keep deep recursion off the end of the stack. Features: `eval` (records and evaluation), `regex` (the `regex` crate for `pattern`), `json` (a JSON reader that keeps numbers exact) | stable |
| `rust/amino-py` | PyO3 bindings, built with maturin as one abi3 wheel per platform for Python 3.10 and later | stable |
| `rust/amino-wasm` | wasm-bindgen bindings in three builds, and a thin TypeScript wrapper in `js/` with an entry point for each | pinned nightly |
| `rust/amino-ffi` | A C ABI over the core, built as the WebAssembly module the Go package embeds and runs with wazero; nothing in it is specific to WebAssembly, so a cgo build could use it too | stable, with the prebuilt standard library, so the committed module can be rebuilt byte for byte on any machine |
| `python/` (later) | The Python package, `amino-lang` on PyPI and `amino` on import, its internals moved onto `amino-py`, its API kept | |
| `typescript/` (later) | The npm package, on `amino-wasm`, with validator and full entry points | |
| `go/` | The Go module, on `amino-ffi` through wazero, its API kept but for `Schema.Export`, which now returns an error | |

The core does what SPEC.md specifies. Host APIs, such as rule sets and match modes (SPEC.md §3.7), stay in each SDK.

The move happens in phases, one pull request each: this one (the core, the bindings as crates, the spec's `pattern` limits, which make this language version 0.2, and CI); the Python package onto the core; the npm package onto WebAssembly; Go through wazero with an `amino-ffi` crate, after measuring per-call overhead and startup; and custom operator and function registration through the bindings, with schema export (SPEC.md §5.10).

### 4. The WebAssembly builds use a pinned nightly toolchain, and nothing else does

The core, the Python extension, and every test build on stable Rust (1.88 or newer). The WebAssembly builds use one pinned nightly toolchain, `nightly-2026-12-06` in `rust/justfile` and `.github/workflows/ci.yml`, with `rust-src`, so that they can rebuild the standard library with `-Zbuild-std` and `-Cpanic=immediate-abort`. That removes panic messages and the formatting they pull in, about 7 KB gzipped of the validator. A panic, which would be a bug, traps without a message, and calls are about 20% slower because the standard library is built for size too.

The pin moves deliberately: change it in `rust/justfile` and `.github/workflows/ci.yml` together, in a pull request where the wrapper conformance passes. If a nightly breaks the build, `just wasm_toolchain=stable wasm_build_std= wasm_rustflags= build-wasm` builds the same bindings on stable, about 7 KB gzipped larger.

The Go package's module, which `amino-ffi` builds, is the exception and uses the stable toolchain CI pins. The Go module commits the built module, since `go get` takes source from Git, so CI rebuilds it and requires the same bytes. A standard library rebuilt with `-Zbuild-std` gave other bytes on another machine, because Cargo hashes the absolute path of the toolchain's library sources into it; the prebuilt one does not. The module is about 56 KB larger for the panic messages it keeps.

### 5. Which WebAssembly build goes where

| Build | Evaluates | `pattern` matcher | gzip, with its JavaScript | Use |
|---|---|---|---|---|
| `validator` | no | none needed | 38.8 KB | the browser composer: validation as the user types |
| `browser` | yes | the browser's `RegExp` | 78.0 KB | apps that evaluate records in the browser |
| `full` | yes | the `regex` crate | 183.1 KB | Node services; the package's default entry point |

The TypeScript host is 7.5 KB gzipped, so the validator is about 5 times its size. Robert chose it for the browser, since it gives the same answers as a server that runs the core with the same limits, because it is the same code, and validates about 6 times faster. One difference remains outside the code: the `browser` build matches `\p{…}` with the browser's Unicode tables and the `full` build with the `regex` crate's, so a character assigned in a newer Unicode version can match a category in one and not the other. SPEC.md names no Unicode version.

**The `browser` build must not evaluate untrusted records on a server.** `RegExp` backtracks, so a pathological pattern such as `(a|a)*b` can take exponential time on a crafted value, and SPEC.md §12 recommends a linear-time matcher because records come from users. Schemas are trusted and records are not, so a server that evaluates records uses the `full` build, the Python extension, or the core. Nothing stops a server from importing the `browser` entry point, so its documentation says so, and the default entry point is the `full` build.

The routing is not a sandbox. The SPEC.md §5.11 limits bound a pattern's size, not how long a backtracking match takes, and `RegExp.test` runs synchronously on the caller's thread, so in a browser too a record the user did not write can stall the page. An app that evaluates such records in the browser runs the `browser` build in a Web Worker it can terminate. The build compiles each schema's patterns with the browser's `RegExp` when the engine is created and refuses the schema with `schema_validation` if one fails (for example on an older runtime whose `RegExp` lacks a Unicode property escape), so a matcher error never surfaces during evaluation, and it keeps at most 256 compiled patterns.

### 6. Every build accepts the same patterns

Regular expression engines bound what they compile differently: the `regex` crate refuses an automaton past 10 MB, such as `\p{L}{1000}`, which `RegExp` compiles, and RE2 and Go refuse nested repetition whose counts multiply past 1,000, such as `(a{100}){100}`. So that every build, and every host, accepts and rejects the same schemas, SPEC.md §5.11 now states exact limits computed from a pattern's text: every range quantifier bound at most 1,000, groups nested at most 32 deep, nested range quantifier counts multiplying to at most 1,000 (RE2's rule), and a cost of at most 10,000. A processor rejects a pattern that breaks one and accepts every other I-Regexp, and a test compiles the worst patterns within the limits with the `regex` crate. This is a spec change, made in the same pull request as this ADR, with corpus cases that the Python, Go, and TypeScript hosts mark as expected failures. It changes which schemas are accepted, so the language version becomes 0.2 (SPEC.md §3.5).

### 7. The bindings report what the spec requires

A validated record is bound to the engine that validated it, and every other engine refuses it with a host error, since its values were checked against that engine's schema, constraints, and mode. Both bindings expose record validation, with the paths loose mode made missing and the `record_validation` error strict mode reports (SPEC.md §8.5), and each record's outcome, for an expression of any type, with `evaluation` for an error (§9.7), apart from the Boolean filter that only matching uses (§9.8). The WebAssembly wrapper writes records with their exact numbers, so `2 ** 60` reaches the core as 1152921504606846976 and not as the different integer `JSON.stringify` writes.

A `Float` zero is positive zero wherever the core produces a `Float` value: from a record, a literal, or a function or operator result. The spike kept the sign; Fable and Neon both reviewed it and agreed it should go, since JSON readers, Python's `json`, and SQL `numeric` already lose it, and keeping it made the core's own builds disagree for the JSON text `-0`. Following Robert's rule of taking the reviewers' consensus, SPEC.md now says so (ADR 007, R29).

### 8. Continuous integration checks the spec and the Rust crates

Amino had no CI, so merging relied on running `just test` by hand. A GitHub Actions workflow now runs on every pull request and on `main`: the grammar check (`just check-spec`); formatting, lints, and tests of the Rust crates, which include the conformance corpus, the grammar oracle, and the stack limits; the same tests on Rust 1.88, the minimum the crates claim; and a job that builds the three WebAssembly builds with the pinned nightly and the Python extension, runs the corpus and generated inputs through each and through the core, and requires identical answers, with each binding leaving out exactly the cases it cannot run yet. Actions are pinned to commits, toolchains and tools to versions, the `wasm-opt` download to a checksum, and Cargo to its lock file. The workflow does not run the Python, Go, or TypeScript hosts' suites yet, and the WebAssembly builds run in Node, not in a browser.

**Why**: the reference implementation is only a reference while it passes the corpus, and the corpus only means something while the grammar check passes.

## Consequences

- SPEC.md §3.6 names the Rust core as the reference implementation and points here.
- A new rule lands in the core in the same pull request as its corpus cases, or the core records an expected failure under the host name `rust`.
- Phases 2 and 3 replace the internals of the published Python and npm packages, so their own conformance runners start passing what the core passes. Until then the published packages behave as they do today.
- Phase 4 measured wazero, against the pure Go host on an Apple M2 Pro: the first engine in a process waits about 200 ms while wazero compiles the module, checking an expression as a user types is about 4 times faster, evaluating is two to three times slower because each record is copied into the module and validated there, and a program that evaluates grows by 3.4 MB stripped. Those costs were accepted for one implementation of the language; `go/CHANGELOG.md` has the numbers. The Go module embeds the built module, since `go get` takes source from Git, so the build is reproducible and CI checks that the committed bytes match the sources.
- Records reach the WebAssembly builds in a binary form, `amino_core::wire`: the npm package writes each record's declared fields by position, numbers as their bits and strings as UTF-8, and the core reads them without parsing text, matching the fields of an object given for a struct field by name as it reads them. Phase 3 wrote records as JSON text, which made evaluating 1,200 records about 4 times slower than in the TypeScript host (issue #32). With the binary form, and the `full` build compiling the core and the bindings for speed rather than size, which costs about 20 KB gzipped, the `full` build evaluates 1,200 records slightly faster than the TypeScript host, and the corpus's small batches about twice as fast. The `browser` and `validator` builds stay compiled for size, and the `browser` build evaluates 1,200 records about a quarter slower than the TypeScript host. `rust/bench/results/ts.json` has the numbers.
- The JavaScript glue copies a string into WebAssembly memory one character at a time, so validating a 10,000-octet expression takes about 25 µs through WebAssembly against 6 µs in the TypeScript host. Shorter expressions are about 6 times faster.
- The applications of a left- or right-associative level are stored and evaluated as one chain, so a million-octet `a or a or …` needs no more stack than `a or a`. Nesting still recurses. On native targets `stacker` moves that recursion to a new stack segment when the current one runs low, so at the maximum depth of 1,000, with 16 custom operator levels, parsing, checking, evaluating, and dropping fit a 128 KB thread. On WebAssembly the engine's own call stack bounds it; V8 overflowed at about 870 levels of parentheses once its code was optimized, and an overflow leaves the instance unusable, so the WebAssembly builds refuse a configured maximum depth above 250. Phase 5 measured again with custom operators, since parsing passes through every precedence level for each level of nesting: in V8 and in wazero, with the builds' 1 MiB stack, 16 custom levels at a maximum depth of 250, or 48 at the default depth of 100, overflowed, and the trap left the npm package's shared instance unusable. The WebAssembly builds now count `3n + 2` units of stack, for `n` precedence levels, the engine's distinct binding powers, for the whole expression and for each level of nesting, and allow 6,000, about 70% of what overflowed for the worst expression shapes. SPEC.md §6.6 requires every operator set a host accepts to support the default maximum depth of 100 and lets a host bound the distinct binding powers at no fewer than 8, so the builds refuse, with `config`, an operator set with more than 19, and a maximum depth above what an accepted one fits; the standard operators still fit 250. Native builds take any number. wazero's interpreter, which the Go package falls back to where its compiler cannot run, allows only 2,000 call frames, so there the Go package asks the core for a budget of 2,700, about 85% of the worst shape measured: 8 distinct binding powers, and a maximum depth of 191 for the standard operators.
- Contributors to the WebAssembly builds need the pinned nightly with `rust-src`, `wasm-bindgen-cli` at the version in `Cargo.lock`, and `wasm-opt`. Contributors to the core need only stable Rust.

## Open Questions

- Where SQL targets live once the Python and Go packages move onto the core: in the core, in each SDK, or in a separate crate.

- When to publish the packages built on the core, and under which names and versions.
