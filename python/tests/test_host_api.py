"""The checks in ../tests/hosts keep the Python, npm, and Go packages alike where SPEC.md leaves behavior to hosts."""

import json
import pathlib

import pytest

import amino
from amino.errors import AminoError
from amino.schema.ast import SchemaType
from amino.schema.parser import parse_schema
from amino.schema.registry import SchemaRegistry

CHECKS = pathlib.Path(__file__).resolve().parents[2] / "tests" / "hosts"
REGISTRATION = json.loads((CHECKS / "registration.json").read_text(encoding="utf-8"))
EXPORT = json.loads((CHECKS / "export.json").read_text(encoding="utf-8"))
PRIMITIVES = {"Int": SchemaType.INT, "Float": SchemaType.FLOAT, "Str": SchemaType.STR, "Bool": SchemaType.BOOL}


def _register(engine: amino.Engine, case: dict) -> None:
    for t in case.get("types", []):
        engine.register_type(t["name"], t["base"], lambda _value: True)
    for d in case.get("operators", []):
        kwargs = {"fn": lambda *_args: True}
        for key in ("symbol", "keyword", "kind", "binding_power", "associativity", "return_type"):
            if key in d:
                kwargs[key] = d[key]
        if "input_types" in d:
            kwargs["input_types"] = tuple(d["input_types"])
        engine.register_operator(**kwargs)
    for name in case.get("functions", []):
        engine.add_function(name, lambda *_args: 1)


@pytest.mark.parametrize("case", REGISTRATION["cases"], ids=lambda c: c["name"])
def test_registration(case):
    try:
        engine = amino.load_schema(REGISTRATION["schema"])
        _register(engine, case)
        engine.freeze()
    except AminoError as e:
        assert e.code == case.get("error"), e
        return
    assert "error" not in case
    if "parse" not in case:
        return
    if "parse_error" in case:
        with pytest.raises(AminoError) as info:
            engine.parse(case["parse"])
        assert info.value.code == case["parse_error"]
    else:
        assert engine.parse(case["parse"]).ast.return_type == case["type"]


def _apply(ast, edit: dict) -> None:
    if "field" in edit:
        struct, _, name = edit["field"].rpartition(".")
        fields = next(s.fields for s in ast.structs if s.name == struct) if struct else ast.fields
        target = next(f for f in fields if f.name == name)
        if "name" in edit:
            target.name = edit["name"]
        if "type" in edit:
            target.schema_type = PRIMITIVES.get(edit["type"], SchemaType.CUSTOM)
            target.type_name = edit["type"]
            target.element_types = []
        if "constraint" in edit:
            target.constraints[edit["constraint"]] = edit["value"]
        if "remove" in edit:
            del target.constraints[edit["remove"]]
    elif "struct" in edit:
        next(s for s in ast.structs if s.name == edit["struct"]).name = edit["name"]
    else:
        fn = next(f for f in ast.functions if f.name == edit["function"])
        if "param" in edit:
            next(p for p in fn.parameters if p.name == edit["param"]).name = edit["name"]
        elif "result" in edit:
            fn.return_type_name = edit["result"]
        else:
            fn.name = edit["name"]


@pytest.mark.parametrize("case", EXPORT["cases"], ids=lambda c: c["name"])
def test_export(case):
    ast = parse_schema(case["schema"])
    registry = SchemaRegistry(ast)
    for edit in case["edits"]:
        _apply(ast, edit)
    if "error" in case:
        with pytest.raises(AminoError) as info:
            registry.export_schema()
        assert info.value.code == case["error"]
    else:
        assert registry.export_schema() == case["export"]


def test_an_expression_schema_exports_what_the_engine_exports():
    engine = amino.load_schema("x: Float {oneOf: [1.5, 2.5]}\ns: Str")
    schema = engine.parse("s = 'a'").schema
    assert schema.export_schema() == engine.export_schema() == "x: Float {oneOf: [1.5, 2.5]}\ns: Str"
