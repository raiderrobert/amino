import json
import pathlib
import time

import amino
from amino.schema.ast import SchemaType
from amino.schema.parser import parse_schema
from amino.schema.registry import SchemaRegistry


def _reg(src: str, custom: set[str] | None = None) -> SchemaRegistry:
    return SchemaRegistry(parse_schema(src), known_custom_types=custom or set())


def test_primitive_field_lookup():
    assert _reg("age: Int").get_field("age").schema_type == SchemaType.INT


def test_missing_field_returns_none():
    assert _reg("age: Int").get_field("nope") is None


def test_dot_notation():
    f = _reg("struct Addr { city: Str }\naddr: Addr").get_field("addr.city")
    assert f.schema_type == SchemaType.STR


def test_deep_dot_notation():
    src = "struct I { x: Int }\nstruct O { inner: I }\nouter: O"
    f = _reg(src).get_field("outer.inner.x")
    assert f is not None and f.schema_type == SchemaType.INT


def test_lookup_follows_a_path_and_stops_at_a_struct_entered_twice():
    reg = _reg("struct A { b: B? }\nstruct B { a: A?, n: Int }\nr: A")
    assert reg.get_field("r.b").type_name == "B"
    assert reg.get_field("r.b.a").type_name == "A"
    assert reg.get_field("r.b.n").type_name == "Int"
    assert reg.get_field("r.b.a.b") is None
    assert reg.get_field("r.n") is None
    assert reg.get_field("r.b.n.x") is None
    assert reg.get_field("") is None


def test_changing_a_returned_field_does_not_change_which_paths_exist():
    reg = _reg("struct A { n: Int }\nstruct B { s: Str }\nroot: A\nother: B")
    root = reg.get_field("root")
    root.type_name = "B"
    root.name = "renamed"
    reg.get_field("other.s").type_name = "A"
    reg._ast.structs[0].fields.append(reg.get_field("other.s"))
    assert reg.get_field("root.n").schema_type == SchemaType.INT
    assert reg.get_field("root.s") is None
    assert reg.get_field("renamed") is None
    assert reg.get_field("root") is root
    assert reg.get_field("other.s").name == "s"
    assert reg.get_field("other.s.n") is None


def test_shared_nested_structs_take_time_linear_in_the_schema():
    depth = 24
    lines = ["struct S0 { v: Int }"]
    lines += [f"struct S{i} {{ a: S{i - 1}?, b: S{i - 1}? }}" for i in range(1, depth + 1)]
    lines += [f"root: S{depth}?", "x: Int"]
    text = "\n".join(lines)
    start = time.perf_counter()
    reg = _reg(text)
    assert reg.get_field("root" + ".b" * depth + ".v").schema_type == SchemaType.INT
    assert reg.get_field("root" + ".a" * depth + ".w") is None
    engine = amino.load_schema(text)
    assert engine.parse("x = 1").schema.get_field("root" + ".a" * depth + ".v").schema_type == SchemaType.INT
    assert engine.eval([{"id": "r", "rule": "x = 1"}], {"x": 1}).matched == ["r"]
    assert time.perf_counter() - start < 1.0


def test_function_lookup():
    f = _reg("f: (a: Int, b: Str?) -> List[Int]?").get_function("f")
    assert f is not None
    assert [(p.name, p.type_name, p.optional) for p in f.parameters] == [("a", "Int", False), ("b", "Str", True)]
    assert (f.return_type_name, f.return_optional) == ("List[Int]", True)


def test_known_type_names_includes_custom():
    assert "ipv4" in _reg("ip: ipv4", custom={"ipv4"}).known_type_names()


def test_struct_field_keeps_its_constraints():
    f = _reg("struct Foo { age: Int {min: 0} }\nx: Foo").get_field("x.age")
    assert f is not None and f.constraints == {"min": 0}


def test_expression_schema_exports_the_engine_schema():
    engine = amino.load_schema("struct P { x: Int {min: 0} }\np: P\nname: Str?\nf: (a: Int, b: Str?) -> Bool")
    expr = engine.parse("p.x = 1")
    assert expr.schema.export_schema() == engine.export_schema()
    assert "struct P { x: Int {min: 0} }" in expr.schema.export_schema()


def _corpus_schemas() -> list[str]:
    corpus = pathlib.Path(__file__).resolve().parents[2] / "spec" / "conformance"
    out = []
    for path in sorted(corpus.glob("*/*.json")):
        doc = json.loads(path.read_text(encoding="utf-8"))
        if isinstance(doc.get("schema"), str):
            out.append(doc["schema"])
        out.extend(c["schema"] for c in doc["cases"] if c.get("expect") == "accept" and "schema" in c)
    return out


def test_a_registry_built_by_hand_exports_text_the_core_reads_back():
    checked = 0
    for text in [*_corpus_schemas(), "c: Str {pattern: '[a-z]+', oneOf: ['ab', 'cd']}\nr: Float {min: 0.000001}"]:
        try:
            engine = amino.load_schema(text)
            expected = engine.export_schema()
        except amino.AminoError:
            continue
        exported = SchemaRegistry(parse_schema(text)).export_schema()
        assert amino.load_schema(exported).export_schema() == expected, text
        checked += 1
    assert checked > 50
