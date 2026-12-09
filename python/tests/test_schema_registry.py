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
