# Amino in Rust

The reference implementation of [`../spec/SPEC.md`](../spec/SPEC.md) ([ADR 008](../docs/adr/008-the-rust-core-is-the-reference-implementation.md)), with Python and WebAssembly bindings. It passes every case in [`../spec/conformance/`](../spec/conformance/README.md), including each eval case's `unknown` and `error` lists.

- `amino-core/`: schema processor, expression validator, and evaluator, on stable Rust. `tests/conformance.rs` runs the corpus; `tests/grammar_oracle.rs` compares the parsers, accepted texts and parse trees, with `spec/grammar/*.peg` and the grammars SPEC.md §6.5 derives for custom operators; `tests/semantics.rs` covers what the corpus cannot, including the stack limits.
- `amino-py/`: PyO3 bindings, built with maturin as one abi3 wheel for Python 3.10 and later, and a thin Python wrapper, `amino_rs`.
- `amino-wasm/`: wasm-bindgen bindings in three builds, and a thin TypeScript wrapper in `js/` with an entry point for each:

  | Build | Entry point | Evaluates | `pattern` matcher | gzip, with its JavaScript | For |
  |---|---|---|---|---|---|
  | `validator` | `validator.js` | no | none needed | 38.8 KB | the browser composer |
  | `browser` | `browser.js` | yes | the browser's `RegExp`, which backtracks | 77.8 KB | evaluating in the browser, in a Web Worker for records the user did not write; never on a server |
  | `full` | `index.js` | yes | the `regex` crate, linear time | 183.0 KB | Node services |

  The WebAssembly builds refuse a configured maximum depth above 250, since the JavaScript engine's call stack, not the core, bounds their recursion (ADR 008).

- `bench/`: checks that the bindings give the same answers as the core, and benchmarks them against the TypeScript and Python hosts. Results are in `bench/results/`.

Neither binding is published. Later changes move the `amino` Python package and the npm package onto them, and add custom operator and function registration to them; until then they skip the corpus files that need registration.

```bash
just test          # fmt, clippy, unit tests, the conformance corpus, and the grammar oracle
just conformance   # pass counts per corpus file
just oracle        # the parsers against the grammars
just wrappers      # builds the bindings; the corpus and generated inputs through each, compared with the core
just bench         # sizes, and speed against the TypeScript and Python hosts
```

The core and the Python wheel build on stable Rust 1.88 or newer. The WebAssembly builds need the nightly toolchain pinned in `justfile`, with `rust-src` and the `wasm32-unknown-unknown` target, plus `wasm-bindgen-cli` at the version in `Cargo.lock`, `wasm-opt` from binaryen, `pnpm`, and `uv`. `AMINO_WASM_TOOLCHAIN` overrides the toolchain name, and `just wasm_toolchain=stable wasm_build_std= wasm_rustflags= build-wasm` builds on stable, about 7 KB gzipped larger. On a Mac whose default rustup toolchain is x86_64, set `RUSTUP_TOOLCHAIN=stable-aarch64-apple-darwin` and `AMINO_WASM_TOOLCHAIN=nightly-2026-12-06-aarch64-apple-darwin` so the Python extension matches the interpreter.
