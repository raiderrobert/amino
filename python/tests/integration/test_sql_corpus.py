"""Run the eval half of spec/conformance through each SQL target.

SPEC.md section 10.1 requires a SQL target to select exactly the records an
expression matches. This loads each eval file's conforming records into
Postgres and ClickHouse, with missing values as NULL and struct fields
flattened into ``outer_inner`` columns, compiles every case, and compares the
selected ids with the corpus. Records a file lists as ``nonconforming`` are
left out, as section 10.1 allows. A case marked ``"sql": "unsupported"``, or
with a ``reject`` field, must instead fail to compile with
UnsupportedExpressionError (section 10.5); those checks need no database. A
case whose ``xfail`` map has a ``python/postgres`` or ``python/clickhouse``
entry is an expected failure for that target.
"""

import json
import pathlib
from typing import Any

import pytest

import amino
from amino.backends.clickhouse import ClickHouseBackend
from amino.backends.postgres import PostgresBackend
from amino.errors import AminoError, UnsupportedExpressionError
from amino.schema.ast import SchemaType
from amino.schema.parser import parse_schema

pytestmark = pytest.mark.integration

CORPUS = pathlib.Path(__file__).resolve().parents[3] / "spec" / "conformance" / "eval"
BASES = {"Int", "Float", "Str", "Bool"}
CUSTOM_BASES = {"ipv4": "Str", "ipv6": "Str", "cidr": "Str", "email": "Str", "uuid": "Str"}
PG_TYPES = {"Int": "bigint", "Float": "double precision", "Str": "text", "Bool": "boolean"}
CH_TYPES = {"Int": "Int64", "Float": "Float64", "Str": "String", "Bool": "Bool"}


TEST_VALIDATORS = {"accept": lambda _value: True, "true_only": lambda value: value is True}


def _columns(schema_text: str, types: list[dict] | None = None) -> list[tuple[str, str, str]]:
    """Flatten a schema into (field path, column name, base type) triples. ``types`` are the file's custom types."""
    ast = parse_schema(schema_text)
    structs = {s.name: s.fields for s in ast.structs}
    bases = {**CUSTOM_BASES, **{t["name"]: t["base"] for t in types or []}}

    def walk(fields, prefix: str) -> list[tuple[str, str, str]]:
        out = []
        for f in fields:
            path = f"{prefix}{f.name}"
            if f.schema_type == SchemaType.CUSTOM and f.type_name in structs:
                out.extend(walk(structs[f.type_name], path + "."))
            elif f.type_name in BASES or f.type_name in bases:
                out.append((path, path.replace(".", "_"), bases.get(f.type_name, f.type_name)))
        return out

    columns = walk(ast.fields, "")
    if "id" not in [p for p, _, _ in columns]:
        columns.insert(0, ("id", "id", "Int"))
    return columns


def _value(record: dict, path: str, base: str) -> Any:
    """The column value for a field path: the conformed value of SPEC.md 8.2, or NULL."""
    cur: Any = record
    for part in path.split("."):
        if not isinstance(cur, dict) or cur.get(part) is None:
            return None
        cur = cur[part]
    if base == "Int":
        return int(cur)
    if base == "Float":
        return float(cur)
    return cur


def _cases() -> list:
    out = []
    for path in sorted(CORPUS.glob("*.json")):
        doc = json.loads(path.read_text(encoding="utf-8"))
        for case in doc["cases"]:
            for target in ("postgres", "clickhouse"):
                marks = []
                reason = case.get("xfail", {}).get(f"python/{target}")
                if reason is not None:
                    marks.append(pytest.mark.xfail(reason=f"python/{target}: {reason}", strict=True))
                out.append(
                    pytest.param(
                        path.stem, doc, case, target, id=f"{target}::{path.stem}::{case['expression']}", marks=marks
                    )
                )
    return out


_LOADED: set[tuple[str, str]] = set()


def _load(stem: str, doc: dict, target: str, conn: Any) -> list[tuple[str, str, str]]:
    columns = _columns(doc["schema"], doc.get("types"))
    if (stem, target) in _LOADED:
        return columns
    table = f"amino_corpus_{stem.replace('-', '_')}"
    skip = set(doc.get("nonconforming", []))
    rows = [[_value(r, p, b) for p, _, b in columns] for r in doc["records"] if r["id"] not in skip]
    names = [c for _, c, _ in columns]
    if target == "postgres":
        with conn.transaction(), conn.cursor() as cur:
            cur.execute(f"DROP TABLE IF EXISTS {table}")
            cur.execute(f"CREATE TABLE {table} ({', '.join(f'{c} {PG_TYPES[b]}' for _, c, b in columns)})")
            cur.executemany(f"INSERT INTO {table} ({', '.join(names)}) VALUES ({', '.join('%s' for _ in names)})", rows)
    else:
        conn.command(f"DROP TABLE IF EXISTS {table}")
        conn.command(
            f"CREATE TABLE {table} ({', '.join(f'{c} Nullable({CH_TYPES[b]})' for _, c, b in columns)}) "
            "ENGINE = MergeTree ORDER BY tuple()"
        )
        conn.insert(table, rows, column_names=names)
    _LOADED.add((stem, target))
    return columns


@pytest.mark.parametrize("stem, doc, case, target", _cases())
def test_sql_target_matches_corpus(stem, doc, case, target, request):
    try:
        engine = amino.load_schema(doc["schema"])
        for t in doc.get("types", []):
            engine.register_type(t["name"], t["base"], TEST_VALIDATORS[t["validator"]])
        engine.freeze()
    except AminoError as exc:
        pytest.fail(f"this host cannot load the schema: {exc}")
    mapping = {p: c for p, c, _ in _columns(doc["schema"], doc.get("types")) if "." in p}
    backend = PostgresBackend(columns=mapping) if target == "postgres" else ClickHouseBackend(columns=mapping)
    if case.get("sql") == "unsupported" or "reject" in case:
        with pytest.raises(UnsupportedExpressionError) as info:
            backend.compile(engine.parse(case["expression"]))
        assert info.value.code == "unsupported"
        return
    conn = request.getfixturevalue("pg_conn" if target == "postgres" else "ch_client")
    _load(stem, doc, target, conn)
    query = backend.compile(engine.parse(case["expression"]))
    table = f"amino_corpus_{stem.replace('-', '_')}"
    if target == "postgres":
        with conn.transaction(), conn.cursor() as cur:
            cur.execute(f"SELECT id FROM {table} WHERE {query.sql}", query.params)
            got = sorted(r[0] for r in cur.fetchall())
    else:
        got = sorted(
            r[0] for r in conn.query(f"SELECT id FROM {table} WHERE {query.sql}", parameters=query.params).result_rows
        )
    skip = set(doc.get("nonconforming", []))
    assert got == [i for i in case["matches"] if i not in skip]
