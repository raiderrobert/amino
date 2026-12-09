# amino for Python

The Python host. It runs the Rust core in [`../rust/`](../rust/README.md), the reference implementation, through a compiled extension, so it parses, type-checks, validates records, and evaluates exactly as [`../spec/SPEC.md`](../spec/SPEC.md) says and passes the whole conformance corpus ([ADR 008](../docs/adr/008-the-rust-core-is-the-reference-implementation.md)). Rule sets, match modes, and the Postgres and ClickHouse targets are Python.

## Install

Not on PyPI yet.

```bash
pip install "git+https://github.com/raiderrobert/amino.git#subdirectory=python"
pip install "amino[postgres] @ git+https://github.com/raiderrobert/amino.git#subdirectory=python"
pip install "amino[clickhouse] @ git+https://github.com/raiderrobert/amino.git#subdirectory=python"
```

Python 3.10 or newer. Installing from Git builds the extension, which needs a Rust toolchain, 1.88 or newer. The database extras are only needed to execute what a SQL target produces; the package imports no driver.

## Use

```python
import amino

engine = amino.load_schema("credit_score: Int\nstate_code: Str")
engine.eval(
    rules=[{"id": "decline", "rule": "credit_score < 600 and state_code in ['CA', 'NY']"}],
    decision={"credit_score": 580, "state_code": "CA"},
).matched   # ['decline']
```

The full public API is in [API.md](API.md). Upgrading from the pure-Python version? [CHANGELOG.md](CHANGELOG.md) lists every change you can notice and what to do about each. The language, the targets, and the security model are documented for all hosts in [`../docs/`](../docs/README.md).

## Layout

```
amino/            the package; docs/architecture.md describes each module
../rust/amino-py/ the extension's Rust source, built into amino/_native by maturin
tests/            unit tests and the conformance runner; no external services
tests/integration/ the SQL corpus and parity suite against Postgres and ClickHouse; skips when they are down
examples/         predate the current API and do not run; being reworked
```

## Develop

From this directory:

```bash
uv sync --all-extras                     # builds the extension; needs Rust
uv run pytest tests                      # includes spec/conformance via test_conformance.py
uv run ruff check amino tests && uv run ruff format --check amino tests
uv run ty check amino
```

`uv sync` and `uv run` rebuild the extension when the Rust source in `../rust/amino-core` or `../rust/amino-py` changes. On a Mac whose default rustup toolchain is x86_64, set `RUSTUP_TOOLCHAIN=stable-aarch64-apple-darwin` so the extension matches the interpreter.

Or `just test`, `just tidy`, `just test-integration` here, or from the repository root, which delegates here. The integration suite needs the databases from `../scripts/dev-db.sh up` (or `just db-up`).
