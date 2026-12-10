# Amino in Rust

The reference implementation of [`../spec/SPEC.md`](../spec/SPEC.md) ([ADR 008](../docs/adr/008-the-rust-core-is-the-reference-implementation.md)), with Python, WebAssembly, and C ABI bindings. It passes every case in [`../spec/conformance/`](../spec/conformance/README.md), including each eval case's `unknown` and `error` lists.

- `amino-core/`: schema processor, expression validator, and evaluator, on stable Rust. `tests/conformance.rs` runs the corpus; `tests/grammar_oracle.rs` compares the parsers, accepted texts and parse trees, with `spec/grammar/*.peg` and the grammars SPEC.md §6.5 derives for custom operators; `tests/semantics.rs` covers what the corpus cannot, including the stack limits.
- `amino-py/`: PyO3 bindings, the extension module `amino._native` of the `amino` package in [`../python/`](../python/README.md), which maturin builds as one abi3 wheel per platform for Python 3.10 and later. They take custom types, custom operators, and functions with Python implementations, and give the package the checked tree its SQL targets walk.
- `amino-wasm/`: wasm-bindgen bindings in three builds, which the npm package in [`../typescript/`](../typescript/README.md) is built on. They take custom types, custom operators, and functions whose implementations the package calls through one JavaScript dispatcher. Records cross in the binary form `amino-core/src/wire.rs` describes, so the core reads numbers and strings without parsing text. `just build-wasm` writes them to `../typescript/wasm/` and builds the package into `../typescript/dist/`.

  | Build | Package entry point | Evaluates | `pattern` matcher | gzip, with the package's JavaScript | For |
  |---|---|---|---|---|---|
  | `validator` | `@raiderrobert/amino/validator` | no | none needed | 44.2 KB | the browser composer |
  | `browser` | `@raiderrobert/amino/browser` | yes | the browser's `RegExp`, which backtracks | 102.7 KB | evaluating in the browser, in a Web Worker for records the user did not write; never on a server |
  | `full` | `@raiderrobert/amino` | yes | the `regex` crate, linear time | 228.2 KB | Node services |

  The `validator` and `browser` builds are compiled for size. The `full` build compiles the core and the bindings for speed, with the Cargo profile `wasm-full`, which costs about 20 KB gzipped and halves the time it takes to load records. The WebAssembly builds refuse a configured maximum depth above 250, since the JavaScript engine's call stack, not the core, bounds their recursion (ADR 008).

- `amino-ffi/`: a C ABI over the core with no glue generator, built as the WebAssembly module the Go package in [`../go/`](../go/README.md) embeds and runs with wazero. Data crosses as small binary messages; custom types, custom operators, and functions call back into the host through two imported functions. `just build-go` writes the module to `../go/internal/core/amino.wasm`, which is committed, since `go get` takes source from Git. The build is reproducible, and CI fails if the committed module differs from a fresh build by a byte.
- `bench/`: checks that the bindings give the same answers as the core, and benchmarks the npm, Python, and Go packages. Results are in `bench/results/`.

The public API is documented where it is defined: `amino-core/src/lib.rs`, `../python/API.md` for the Python package, with `../python/amino/_core.py` as the thin layer the checks here use, and `../typescript/README.md` for the npm package, with `../typescript/src/core.ts` as its thin layer. Nothing is published. Every binding runs every corpus file that applies to it.

```bash
just test          # fmt, clippy, unit tests, the conformance corpus, and the grammar oracle
just conformance   # pass counts per corpus file
just oracle        # the parsers against the grammars
just wrappers      # builds the bindings; the corpus and generated inputs through each, compared with the core
just bench         # sizes, and the speed of the npm and Python packages
just build-go      # the Go package's WebAssembly module
bash bench/go/bench.sh [baseline]  # the Go package's speed and size, and another version's
```

What each recipe needs (`.github/workflows/ci.yml` pins the exact versions CI uses):

- `just test`, `just conformance`, `just oracle`: stable Rust 1.88 or newer.
- `just build-py`: also `uv`, which fetches Python 3.12 for `bench/.venv`, and builds the wheel of `../python`.
- `just build-wasm`: the nightly toolchain pinned in `justfile`, with `rust-src` and the `wasm32-unknown-unknown` target; `wasm-bindgen-cli` at the version in `Cargo.lock`; `wasm-opt` from binaryen; and `pnpm`. `AMINO_WASM_TOOLCHAIN` overrides the toolchain name, and `just wasm_toolchain=stable wasm_build_std= wasm_rustflags= build-wasm` builds on stable, about 7 KB gzipped larger.
- `just build-go`: stable Rust at exactly the version CI pins, 1.100.1, with the `wasm32-unknown-unknown` target, and `wasm-opt` from binaryen at the version CI pins, `version_123`, since other versions give other bytes. It uses the prebuilt standard library rather than rebuilding it on the nightly toolchain, because a rebuilt one depends on where the toolchain is installed. `AMINO_FFI_TOOLCHAIN` overrides the toolchain name, such as `stable-aarch64-apple-darwin` on a Mac whose default host is x86_64.
- `just wrappers`: both of the above, and Node 22 or newer.
- `just bench`: also `brotli`. On a Mac whose default rustup toolchain is x86_64, set `RUSTUP_TOOLCHAIN=stable-aarch64-apple-darwin` and `AMINO_WASM_TOOLCHAIN=nightly-2026-12-06-aarch64-apple-darwin` so the Python extension matches the interpreter.
