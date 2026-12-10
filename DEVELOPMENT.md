# Development

One repository, one language, several hosts. [ADR 006](docs/adr/006-repository-layout-for-multiple-hosts.md) explains the layout.

```
spec/           the specification: SPEC.md, grammar/ (PEG), and conformance/ (JSON corpus)
docs/           language-agnostic docs and ADRs; docs/README.md orders them
rust/           reference implementation (ADR 008): amino-core, its Python and WebAssembly bindings, and their bench
python/         the Python host, on the Rust core; README, API.md, tests, toolchain
typescript/     the npm package, on the Rust core compiled to WebAssembly: validate in the browser, evaluate in Node; no SQL targets
go/             full runtime for services: parse, validate, evaluate, Postgres and ClickHouse targets
scripts/        shared tooling: check_grammar.py checks the corpus against the grammars; dev-db.sh starts databases
```

## Working on a host

Toolchains: Rust 1.88 or newer; Python 3.10 or newer with `uv`; Go 1.22 or newer; Node 20 or newer with `pnpm` (22 or newer for the `rust/` wrapper tests); Docker for the SQL parity suite; [`just`](https://just.systems) for the root recipes. The WebAssembly builds in `rust/` also need the nightly toolchain pinned in `rust/justfile`, with `rust-src`, plus `wasm-bindgen-cli` and `wasm-opt`.

Each host directory is self-contained and uses its own toolchain. For Rust:

```bash
cd rust
just test                                # fmt, clippy, unit tests, the conformance corpus, and the grammar oracle
just conformance                         # pass counts per corpus file
just oracle                              # the parsers against spec/grammar/*.peg
just wrappers                            # builds the bindings; the corpus through each, compared with the core
```

For Python:

```bash
cd python
uv sync --all-extras                     # builds the extension from ../rust/amino-py
uv run pytest tests                      # unit tests and the conformance corpus
uv run ruff check amino tests && uv run ruff format --check amino tests
uv run ty check amino
```

For Go:

```bash
cd go
go test ./...                            # unit tests and the conformance corpus
go vet ./... && gofmt -l .
```

For TypeScript:

```bash
cd rust && just build-wasm                   # builds the WebAssembly modules into typescript/wasm/, and the package
cd ../typescript
pnpm typecheck && pnpm test                  # tests include the conformance corpus
```

Building the WebAssembly modules needs the nightly toolchain pinned in `rust/justfile`, `wasm-bindgen-cli`, and `wasm-opt`; see `rust/README.md`.

The root `justfile` delegates to the hosts that exist; `just --list` shows every recipe:

```bash
just check-spec         # the corpus against the PEG grammars, with a pinned PEG library
just test               # check-spec, then every host's tests; integration tests skip without databases
just tidy
just db-up              # postgres:16 on :55432, clickhouse:24.8 on :18123, via Docker
just test-integration   # SQL parity suites and the eval corpus through each SQL target, against live databases
just db-down
just python::tidy       # one host's recipe, run from the root
just rust::wrappers
```

Ports are non-default to avoid a local Postgres on 5432. Override with `AMINO_PG_PORT` and `AMINO_CH_PORT` for the script, and `AMINO_PG_DSN` and `AMINO_CH_URL` for the tests.

## Working on the language

[`spec/SPEC.md`](spec/SPEC.md), the grammars in `spec/grammar/`, and the corpus in `spec/conformance/` are the specification. No host decides what the language means, including the reference implementation ([ADR 007](docs/adr/007-the-specification-is-normative.md)). A change to what the language accepts or means is a language change, and it lands in this order:

1. Change `spec/SPEC.md`. New language features start from the open issues in SPEC.md §15.
2. Change `spec/grammar/` if the syntax changed.
3. Add cases to `spec/conformance/` that fail on the old behaviour. Give every reject case a `grammar` field saying whether its text is well formed. Run `just check-spec`.
4. Run every host's conformance tests. Add the host and a reason to the `xfail` map of each case a host fails.
5. Fix hosts, and remove their `xfail` entries as each passes.
6. Update the guides in `docs/`.

When a host and the spec disagree, the host has a bug or the spec has a gap. Close a gap in SPEC.md first; never change a corpus case to match a host without changing SPEC.md in the same pull request. Error codes are listed in SPEC.md §11; a new kind of rejection gets a code there before any host reports it.

## Conventions

- Conventional commit messages: `feat:`, `fix:`, `docs:`, `test:`, `chore:`. Prefix host-specific work with the host when it helps: `feat(python):`, `feat(go):`.
- Every new target goes into a parity suite and runs the eval half of the corpus. A target that can disagree with the others on a supported expression is a defect.
- A change that affects a guarantee in `docs/security.md` updates the status table there in the same pull request.
- Python: line length 120, type hints on public signatures. CI checks `amino/` and `tests/` with ruff and `amino/` with ty; `examples/` predates the current API and is not checked.

## Releases

No host is published yet. Each host will version independently on its own registry once it has a first release; the language itself is versioned by [`spec/SPEC.md`](spec/SPEC.md), currently 0.2.
