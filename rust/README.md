# Amino in Rust (spike)

A Rust implementation of [`../spec/SPEC.md`](../spec/SPEC.md), with WebAssembly and Python wrappers. It passes every case in [`../spec/conformance/`](../spec/conformance/README.md). [`SPIKE.md`](SPIKE.md) has the findings, the numbers, and the recommendation.

- `amino-core/`: schema processor, expression validator, and evaluator. `tests/grammar_oracle.rs` checks the parsers against `spec/grammar/*.peg`.
- `amino-wasm/`: wasm-bindgen bindings and a TypeScript wrapper in `js/`, with a full build and a smaller validator-only build.
- `amino-py/`: PyO3 bindings, built with maturin as one abi3 wheel, and a Python wrapper, `amino_rs`.
- `bench/`: checks that the wrappers give identical answers, and benchmarks against the TypeScript and Python hosts.

```bash
just test          # fmt, clippy, unit tests, corpus, grammar oracle
just conformance   # corpus and generated inputs through the core and both wrappers, compared
just bench         # sizes and speed against the existing hosts
```

Needs the `wasm32-unknown-unknown` target, `wasm-bindgen-cli` 0.2.130, `wasm-opt` from binaryen, `pnpm`, and `uv`. On a Mac whose default rustup toolchain is x86_64, set `RUSTUP_TOOLCHAIN=stable-aarch64-apple-darwin` so the Python extension matches the interpreter.
