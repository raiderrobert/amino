# Root justfile. Host-specific work is delegated to each host's directory.
# `just --list` shows every recipe; `just python::<recipe>` runs one host's recipe directly.

mod python
mod rust

# List the available recipes.
default:
    @just --list

# Install every host's dependencies.
install-dependencies: python::install-dependencies

# Format and type-check every host.
tidy: python::tidy rust::tidy tidy-go tidy-ts

tidy-go:
    cd go && test -z "$(gofmt -l . ../rust/bench/go)" && go vet ./...

tidy-ts: rust::build-wasm
    cd typescript && pnpm typecheck

# Run the grammar check and every host's tests. Integration tests skip when the databases are down.
test: check-spec test-python test-rust test-go test-ts

# Check the conformance corpus against the PEG grammars in spec/grammar/.
check-spec:
    uv run --locked --script scripts/check_grammar.py

test-python: python::test

test-rust: rust::test

# The Go package embeds the core as go/internal/core/amino.wasm; `just rust::build-go` rebuilds it.
test-go:
    cd go && go vet ./... && go test ./...

# Builds the WebAssembly modules first, which needs the toolchain rust/justfile pins.
test-ts: rust::build-wasm
    cd typescript && pnpm typecheck && pnpm test

# Run the SQL parity suites against live Postgres and ClickHouse.
test-integration: python::test-integration

# Tidy, then test.
qa: tidy test

# Start Postgres and ClickHouse in Docker (idempotent).
db-up:
    scripts/dev-db.sh up

# Stop and remove the Docker databases.
db-down:
    scripts/dev-db.sh down
