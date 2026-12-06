# amino for Python

The Python host. It conforms to [`../spec/SPEC.md`](../spec/SPEC.md) like every other host and does not decide what the language means ([ADR 007](../docs/adr/007-the-specification-is-normative.md)); where it falls short, the conformance corpus marks the case as an expected failure for Python. The reference implementation is now the Rust core in [`../rust/`](../rust/README.md), and a later change moves this package's internals onto it, keeping its API ([ADR 008](../docs/adr/008-the-rust-core-is-the-reference-implementation.md)).

## Install

Not on PyPI yet.

```bash
pip install "git+https://github.com/raiderrobert/amino.git#subdirectory=python"
pip install "amino[postgres] @ git+https://github.com/raiderrobert/amino.git#subdirectory=python"
pip install "amino[clickhouse] @ git+https://github.com/raiderrobert/amino.git#subdirectory=python"
```

Python 3.10 or newer. The database extras are only needed to execute what a SQL target produces; the package imports no driver.

## Use

```python
import amino

engine = amino.load_schema("credit_score: Int\nstate_code: Str")
engine.eval(
    rules=[{"id": "decline", "rule": "credit_score < 600 and state_code in ['CA', 'NY']"}],
    decision={"credit_score": 580, "state_code": "CA"},
).matched   # ['decline']
```

The full public API is in [API.md](API.md). The language, the targets, and the security model are documented for all hosts in [`../docs/`](../docs/README.md).

## Layout

```
amino/            the package; docs/architecture.md describes each module
tests/            unit tests and the conformance runner; no external services
tests/integration/ parity suite against Postgres and ClickHouse; skips when they are down
examples/         predate the current API and do not run; being reworked
```

## Develop

From this directory:

```bash
uv sync --all-extras
uv run pytest tests                      # includes spec/conformance via test_conformance.py
uv run ruff check && uv run ruff format --check
uv run ty check amino
```

Or `just test`, `just tidy`, `just test-integration` here, or from the repository root, which delegates here. The integration suite needs the databases from `../scripts/dev-db.sh up` (or `just db-up`).
