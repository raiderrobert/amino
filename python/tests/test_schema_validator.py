"""Schema validation (SPEC.md section 5.8), done by the core when registration closes."""

import pytest

import amino
from amino.errors import SchemaValidationError


def _validate(schema: str) -> None:
    amino.load_schema(schema).freeze()


def test_valid_passes():
    _validate("age: Int\nname: Str")


def test_duplicate_field_raises_at_once():
    with pytest.raises(SchemaValidationError, match="more than once") as info:
        amino.load_schema("age: Int\nage: Str")
    assert info.value.code == "schema_validation"


def test_unknown_type_raises_when_registration_closes():
    engine = amino.load_schema("addr: UnknownStruct")
    with pytest.raises(SchemaValidationError, match="UnknownStruct"):
        engine.freeze()


def test_type_registered_after_the_schema_passes():
    engine = amino.load_schema("code: zipcode")
    engine.register_type("zipcode", base="Str", validator=lambda v: len(v) == 5)
    engine.freeze()


def test_known_custom_type_passes():
    _validate("ip: ipv4")


def test_circular_struct_raises():
    with pytest.raises(SchemaValidationError):
        _validate("struct A { b: B }\nstruct B { a: A }")


def test_valid_nested_struct_passes():
    _validate("struct Addr { city: Str }\nstruct User { addr: Addr }")


def test_duplicate_struct_field_raises():
    with pytest.raises(SchemaValidationError):
        _validate("struct Foo { x: Int, x: Str }")


def test_constraint_key_must_fit_the_type():
    with pytest.raises(SchemaValidationError):
        _validate("age: Int {minLength: 1}")


def test_failed_validation_leaves_registration_open():
    engine = amino.load_schema("code: zipcode")
    with pytest.raises(SchemaValidationError):
        engine.freeze()
    engine.register_type("zipcode", base="Str", validator=lambda v: True)
    engine.freeze()


def test_an_error_no_registration_can_fix_is_raised_at_once():
    with pytest.raises(SchemaValidationError, match="more than once"):
        amino.load_schema("x: Missing\nx: Int")


def test_an_unknown_name_that_cannot_be_registered_is_raised_at_once():
    with pytest.raises(SchemaValidationError):
        amino.load_schema("x: Date")


@pytest.mark.parametrize(
    "schema, base",
    [("x: Missing {min: 1}", "Int"), ("x: Missing {minLength: 1}", "Str"), ("a: P\nb: Q {min: 0.5}", "Float")],
)
def test_constraints_that_depend_on_a_later_registration_wait_for_it(schema, base):
    engine = amino.load_schema(schema)
    for name in ("Missing", "P", "Q"):
        if name in schema:
            engine.register_type(name, base=base if name != "P" else "Str", validator=lambda v: True)
    engine.freeze()


def test_a_later_registration_with_the_wrong_base_fails_when_registration_closes():
    engine = amino.load_schema("x: Missing {min: 1}")
    engine.register_type("Missing", base="Str", validator=lambda v: True)
    with pytest.raises(SchemaValidationError):
        engine.freeze()


def test_a_duplicate_is_raised_at_once_even_with_many_unregistered_types():
    with pytest.raises(SchemaValidationError, match="more than once"):
        amino.load_schema("a: T1\nb: T2\nc: T3\nd: T4\ne: T5\nx: Int\nx: Str")


def test_many_unregistered_types_wait_for_registration():
    engine = amino.load_schema("a: T1\nb: T2\nc: T3\nd: T4\ne: T5")
    for name in ("T1", "T2", "T3", "T4", "T5"):
        engine.register_type(name, base="Str", validator=lambda v: True)
    engine.freeze()
