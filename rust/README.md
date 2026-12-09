# Amino in Rust

The reference implementation of [`../spec/SPEC.md`](../spec/SPEC.md) ([ADR 008](../docs/adr/008-the-rust-core-is-the-reference-implementation.md)), with Python and WebAssembly bindings. It passes every case in [`../spec/conformance/`](../spec/conformance/README.md), including each eval case's `unknown` and `error` lists.

- `amino-core/`: schema processor, expression validator, and evaluator, on stable Rust. `tests/conformance.rs` runs the corpus; `tests/grammar_oracle.rs` compares the parsers, accepted texts and parse trees, with `spec/grammar/*.peg` and the grammars SPEC.md §6.5 derives for custom operators; `tests/semantics.rs` covers what the corpus cannot, including the stack limits.
- `amino-py/`: PyO3 bindings, the extension module `amino._native` of the `amino` package in [`../python/`](../python/README.md), which maturin builds as one abi3 wheel per platform for Python 3.10 and later. They take custom types, custom operators, and functions with Python implementations, and give the package the checked tree its SQL targets walk.
- `amino-wasm/`: wasm-bindgen bindings in three builds, and a thin TypeScript wrapper in `js/` with an entry point for each:

  `just build-wasm` writes the entry points to `amino-wasm/js/dist/`. An `Engine`, `Rule`, or `Records` holds WebAssembly memory: call its `free()` when done.

  | Build | Entry point | Evaluates | `pattern` matcher | gzip, with its JavaScript | For |
  |---|---|---|---|---|---|
  | `validator` | `validator.js` | no | none needed | 38.8 KB | the browser composer |
  | `browser` | `browser.js` | yes | the browser's `RegExp`, which backtracks | 79.0 KB | evaluating in the browser, in a Web Worker for records the user did not write; never on a server |
  | `full` | `index.js` | yes | the `regex` crate, linear time | 184.0 KB | Node services |

  The WebAssembly builds refuse a configured maximum depth above 250, since the JavaScript engine's call stack, not the core, bounds their recursion (ADR 008).

- `bench/`: checks that the bindings give the same answers as the core, and benchmarks them against the TypeScript host and the Python package. Results are in `bench/results/`.

The public API is documented where it is defined: `amino-core/src/lib.rs`, `../python/API.md` for the Python package, with `../python/amino/_core.py` as the thin layer the checks here use, and `amino-wasm/js/src/`. Nothing is published. A later change moves the npm package onto the WebAssembly bindings and adds custom operator and function registration to them; until then they skip the corpus files that need registration. The Python binding runs every corpus file.

```bash
just test          # fmt, clippy, unit tests, the conformance corpus, and the grammar oracle
just conformance   # pass counts per corpus file
just oracle        # the parsers against the grammars
just wrappers      # builds the bindings; the corpus and generated inputs through each, compared with the core
just bench         # sizes, and speed against the TypeScript host and of the Python package
```

What each recipe needs (`.github/workflows/ci.yml` pins the exact versions CI uses):

- `just test`, `just conformance`, `just oracle`: stable Rust 1.88 or newer.
- `just build-py`: also `uv`, which fetches Python 3.12 for `bench/.venv`, and builds the wheel of `../python`.
- `just build-wasm`: the nightly toolchain pinned in `justfile`, with `rust-src` and the `wasm32-unknown-unknown` target; `wasm-bindgen-cli` at the version in `Cargo.lock`; `wasm-opt` from binaryen; and `pnpm`. `AMINO_WASM_TOOLCHAIN` overrides the toolchain name, and `just wasm_toolchain=stable wasm_build_std= wasm_rustflags= build-wasm` builds on stable, about 7 KB gzipped larger.
- `just wrappers`: both of the above, and Node 22 or newer.
- `just bench`: also `brotli`. On a Mac whose default rustup toolchain is x86_64, set `RUSTUP_TOOLCHAIN=stable-aarch64-apple-darwin` and `AMINO_WASM_TOOLCHAIN=nightly-2026-12-06-aarch64-apple-darwin` so the Python extension matches the interpreter.
