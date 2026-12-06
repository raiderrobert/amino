# Amino in Rust (spike)

A Rust implementation of [`../spec/SPEC.md`](../spec/SPEC.md), with WebAssembly and Python wrappers. It passes every case in [`../spec/conformance/`](../spec/conformance/README.md). [`SPIKE.md`](SPIKE.md) has the findings, the numbers, and the recommendation.

- `amino-core/`: schema processor, expression validator, and evaluator. `tests/grammar_oracle.rs` checks the parsers against `spec/grammar/*.peg`.
- `amino-wasm/`: wasm-bindgen bindings and a TypeScript wrapper in `js/`, in three builds: `full` for Node, `browser` (matches `pattern` with the browser's RegExp), and the smallest, `validator`.
- `amino-py/`: PyO3 bindings, built with maturin as one abi3 wheel, and a Python wrapper, `amino_rs`.
- `bench/`: checks that the wrappers give identical answers, and benchmarks against the TypeScript and Python hosts.

```bash
just test          # fmt, clippy, unit tests, corpus, grammar oracle
just conformance   # corpus and generated inputs through the core and both wrappers, compared
just bench         # sizes and speed against the existing hosts
```

Needs a nightly toolchain with `rust-src` and the `wasm32-unknown-unknown` target for the WebAssembly builds (`AMINO_WASM_TOOLCHAIN` names it; `just wasm_toolchain=stable wasm_build_std= wasm_rustflags= build-wasm` builds on stable, larger), plus `wasm-bindgen-cli` 0.2.130, `wasm-opt` from binaryen, `pnpm`, and `uv`. The core and the Python wheel build on stable. On a Mac whose default rustup toolchain is x86_64, set `RUSTUP_TOOLCHAIN=stable-aarch64-apple-darwin` and `AMINO_WASM_TOOLCHAIN=nightly-aarch64-apple-darwin` so the Python extension matches the interpreter.
