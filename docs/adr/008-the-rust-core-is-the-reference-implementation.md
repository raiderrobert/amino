# ADR 008: The Rust Core Is the Reference Implementation

**Date**: 2026-12-06
**Status**: Proposed. Robert approved the direction on 2026-12-06: the Rust core becomes the reference implementation, and the browser gets the nightly validator build.
**Supersedes**: the sentence in ADR 007 decision 5 that makes Python the reference implementation today.

## Context

[ADR 007](007-the-specification-is-normative.md) made `spec/` normative and left one question open: the Rust implementation, its scope, how the other hosts relate to it, and when it becomes the reference. A spike (draft PR #28) answered it. A Rust core passed the whole conformance corpus, a WebAssembly build and a Python extension built on it gave identical answers, and validating an expression was 4 to 13 times faster than in the current hosts. The cost was size in the browser, which the spike then cut from 56 KB to 30 KB gzipped for a validator-only build.

Today three hosts implement the language separately: Python, Go, and TypeScript. Each carries expected failures for rules the others already meet, and each new rule has to be written three times. The point of a reference implementation is one complete, current implementation of the spec that the others can be measured against, and the point of a shared core is that most of them stop being separate.

## Decisions

### 1. The Rust core is the reference implementation

`rust/amino-core` is Amino's reference implementation. It is below the spec, exactly as ADR 007 decision 5 says a reference implementation is: it conforms like any host, has no authority to decide behavior, and records an expected failure in a case's `xfail` map like any host when it falls short (SPEC.md §3.4). It runs every corpus case, and because it reports outcomes (SPEC.md §9.7), it checks each eval case's `unknown` and `error` lists as well as its matches.

Python stops being the reference implementation. It stays a host, with its own expected failures, until its internals move onto the core.

**Why**: the core is the only implementation that passes the whole corpus, and the one the other hosts are moving onto.

### 2. The parsers are hand-written and checked against the grammars

The schema and expression parsers are recursive descent, one function per rule of `schema.peg` and `rules.peg`. A test translates both grammar files into pest syntax, runs them on pest's grammar VM, and requires the parsers to agree on every corpus text and on generated ones. For parse files with custom operators, it builds the grammar SPEC.md §6.5 derives, written from the spec independently of the parser, and checks the parser against that too.

**Why not a parser generator at runtime**: §6.5 derives a new grammar per engine from its operator table, while generators compile one grammar at build time; and §7.7 reports `depth_exceeded` on text that is cut short, by a depth defined on the text, which a hand-written parser checks as it consumes each token. The oracle test gives the assurance a generator would, that the parser is the grammar.

### 3. One core, thin bindings, and SDKs on top

| Path | What it is | Builds on |
|---|---|---|
| `rust/amino-core` | Schema processor, expression validator, and evaluator. No FFI. Features: `eval` (records and evaluation), `regex` (the `regex` crate for `pattern`), `json` (a JSON reader that keeps numbers exact) | stable |
| `rust/amino-py` | PyO3 bindings, built with maturin as one abi3 wheel per platform for Python 3.10 and later | stable |
| `rust/amino-wasm` | wasm-bindgen bindings in three builds, and a thin TypeScript wrapper in `js/` with an entry point for each | pinned nightly |
| `rust/amino-ffi` (later) | A C ABI for wazero and cgo | stable |
| `python/` (later) | The PyPI package `amino`, its internals moved onto `amino-py`, its API kept | |
| `typescript/` (later) | The npm package, on `amino-wasm`, with validator and full entry points | |
| `go/` (later) | The Go module, on `amino-ffi` through wazero | |

The core does what SPEC.md specifies. Host APIs, such as rule sets and match modes (SPEC.md §3.7), stay in each SDK.

The move happens in phases, one pull request each: this one (the core, the bindings as crates, the spec's pattern cost limit, and CI); the Python package onto the core; the npm package onto WebAssembly; Go through wazero with an `amino-ffi` crate, after measuring per-call overhead and startup; and custom operator and function registration through the bindings, with schema export (SPEC.md §5.10).

### 4. The WebAssembly builds use a pinned nightly toolchain, and nothing else does

The core, the Python extension, and every test build on stable Rust (1.88 or newer). The WebAssembly builds use one pinned nightly toolchain, `nightly-2026-12-06` in `rust/justfile` and `.github/workflows/ci.yml`, with `rust-src`, so that they can rebuild the standard library with `-Zbuild-std` and `-Cpanic=immediate-abort`. That removes panic messages and the formatting they pull in, which is about 5 KB gzipped of the validator. A panic, which would be a bug, traps without a message, and calls are about 20% slower because the standard library is built for size too.

The pin moves deliberately: change it in `rust/justfile` and `.github/workflows/ci.yml` together, in a pull request where the wrapper conformance passes. If a nightly breaks the build, `just wasm_toolchain=stable wasm_build_std= wasm_rustflags= build-wasm` builds the same bindings on stable, about 5 KB gzipped larger.

### 5. Which WebAssembly build goes where

| Build | Evaluates | `pattern` matcher | gzip, with its JavaScript | Use |
|---|---|---|---|---|
| `validator` | no | none needed | 35.5 KB | the browser composer: validation as the user types |
| `browser` | yes | the browser's `RegExp` | 66.3 KB | apps that evaluate records in the browser |
| `full` | yes | the `regex` crate | 172.5 KB | Node services |

The TypeScript host is 7.5 KB gzipped, so the validator is about 5 times its size. Robert chose it for the browser, since it gives the same answers as the server, because it is the same code, and validates about 6 times faster.

**The `browser` build must not evaluate untrusted records on a server.** `RegExp` backtracks, so a pathological pattern such as `(a|a)*b` can take exponential time on a crafted value, and SPEC.md §12 recommends a linear-time matcher because records come from users. Schemas are trusted and records are not, so a server that evaluates records uses the `full` build, the Python extension, or the core. The `browser` build's own documentation says so.

### 6. Every build accepts the same patterns

The two matchers bound the patterns they will compile differently: the `regex` crate refuses an automaton past 10 MB, such as `\p{L}{1000}`, which `RegExp` compiles. So that every build, and every host, accepts and rejects the same schemas, SPEC.md §5.11 now gives a pattern a cost computed from its text and rejects a cost over 10,000, a limit both matchers meet. This is a spec change, made in the same pull request as this ADR, with corpus cases that the Python, Go, and TypeScript hosts mark as expected failures.

### 7. Continuous integration checks the spec and the Rust crates

Amino had no CI, so merging relied on running `just test` by hand. A GitHub Actions workflow now runs on every pull request and on `main`: the grammar check (`just check-spec`); formatting, lints, and tests of the Rust crates, which include the conformance corpus and the grammar oracle; and a job that builds the three WebAssembly builds with the pinned nightly and the Python extension, runs the corpus through each, and requires identical answers. The workflow does not run the Python, Go, or TypeScript hosts' suites yet.

**Why**: the reference implementation is only a reference while it passes the corpus, and the corpus only means something while the grammar check passes.

## Consequences

- SPEC.md §3.6 names the Rust core as the reference implementation and points here.
- A new rule lands in the core in the same pull request as its corpus cases, or the core records an expected failure under the host name `rust`.
- Phases 2 and 3 replace the internals of the published Python and npm packages, so their own conformance runners start passing what the core passes. Until then the published packages behave as they do today.
- The Go host stays separate until phase 4 has measured wazero. Its expected failures stay.
- The JavaScript glue copies a string into WebAssembly memory one character at a time, so validating a 10,000-octet expression takes about 25 µs through WebAssembly against 6 µs in the TypeScript host. Shorter expressions are about 6 times faster.
- Parsing at the maximum configurable depth of 1,000 needs about 1.4 MB of stack in a release build, and fits WebAssembly's 1 MB default because its frames are smaller. A debug build needs about 7 KB per level, so a deployer who raises the depth limit should not run debug builds on small thread stacks.
- Contributors to the WebAssembly builds need the pinned nightly with `rust-src`, `wasm-bindgen-cli` at the version in `Cargo.lock`, and `wasm-opt`. Contributors to the core need only stable Rust.

## Open Questions

- Whether wazero's per-call overhead and startup are acceptable for Go (phase 4).
- When to publish the packages built on the core, and under which names and versions.
- Whether the browser build should read records from JavaScript objects directly instead of JSON text, to save the serialization on each call.
