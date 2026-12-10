import decimal
import math
import re
from collections.abc import Callable
from typing import Any

from amino.errors import SchemaParseError, SchemaValidationError

from .ast import FieldDefinition, FunctionDefinition, SchemaAST, SchemaType
from .parser import parse_schema


class SchemaRegistry:
    """Looks up a parsed schema's fields by path and its functions by name. The core validates the schema.

    ``export`` gives the schema text ``export_schema()`` returns; ``Engine.parse()`` passes the core's export. Without
    it, the parsed declarations are written back as schema text.
    """

    def __init__(
        self,
        ast: SchemaAST,
        known_custom_types: set[str] | None = None,
        *,
        export: Callable[[], str] | None = None,
    ):
        self._ast = ast
        self._custom = set(known_custom_types or ())
        self._export = export
        self._struct_map = {s.name: s for s in ast.structs}
        self._top = {f.name: (f, f.type_name) for f in ast.fields}
        self._struct_fields = {s.name: {f.name: (f, f.type_name) for f in s.fields} for s in ast.structs}
        self._orders = {id(f): list(f.constraints) for f in (*ast.fields, *(f for s in ast.structs for f in s.fields))}

    def get_field(self, path: str) -> FieldDefinition | None:
        """The field at a dotted path, or None.

        The path is followed one name at a time through struct fields, so a lookup takes time linear in the path,
        whatever the schema's shape. A path that enters the same struct twice finds nothing. The paths are the
        schema's as the registry was built: changing a returned field does not change which paths exist.
        """
        first, *rest = path.split(".")
        found = self._top.get(first)
        entered: set[str] = set()
        for name in rest:
            if found is None:
                return None
            type_name = found[1]
            fields = self._struct_fields.get(type_name)
            if fields is None or type_name in entered:
                return None
            entered.add(type_name)
            found = fields.get(name)
        return None if found is None else found[0]

    def get_function(self, name: str) -> FunctionDefinition | None:
        """Return the FunctionDefinition for name, or None."""
        return next((f for f in self._ast.functions if f.name == name), None)

    def is_struct(self, type_name: str) -> bool:
        return type_name in self._struct_map

    def known_type_names(self) -> set[str]:
        return {"Int", "Float", "Str", "Bool"} | set(self._struct_map) | self._custom

    def export_schema(self) -> str:
        """The schema as schema text (SPEC.md section 5.10): structs, then fields, then functions, one per line.

        An expression's schema gives the engine's export. A registry built by hand writes what its declarations hold,
        with each field's constraints in the order the schema wrote them and any added ones after, by key. It raises
        SchemaValidationError for anything schema text cannot say, such as a name that is not a name or is a reserved
        word, a type that does not parse, a string with a quote or a line break in it, or a number no literal can
        hold where it is, rather than write text that means something else or does not parse.
        """
        if self._export is not None:
            return self._export()
        lines = [
            f"struct {_name(s.name)} {{ {', '.join(self._field(f) for f in s.fields)} }}" for s in self._ast.structs
        ]
        lines.extend(self._field(f) for f in self._ast.fields)
        for fn in self._ast.functions:
            params = ", ".join(
                f"{_name(p.name)}: {_type(p.type_name)}{'?' if p.optional else ''}" for p in fn.parameters
            )
            result = f"{_type(fn.return_type_name)}{'?' if fn.return_optional else ''}"
            lines.append(f"{_name(fn.name)}: ({params}) -> {result}")
        text = "\n".join(lines)
        try:
            parse_schema(text)
        except SchemaParseError as e:
            raise SchemaValidationError(f"the schema cannot be written as schema text: {e.message}") from None
        return text

    def _field(self, f: FieldDefinition) -> str:
        ty = f"List[{'|'.join(f.element_types)}]" if f.schema_type == SchemaType.LIST else f.type_name
        text = f"{_name(f.name)}: {_type(ty)}{'?' if f.optional else ''}"
        written = [k for k in self._orders.get(id(f), []) if k in f.constraints]
        keys = written + sorted(k for k in f.constraints if k not in written)
        if keys:
            base = _base(ty)
            parts = (f"{_name(k)}: {_value(f.constraints[k], k, base, 0)}" for k in keys)
            text += " {" + ", ".join(parts) + "}"
        return text


_NAME = re.compile(r"[A-Za-z_][A-Za-z0-9_]*")
_KEYWORDS = {"and", "contains", "false", "in", "not", "or", "true"}
_BOUNDS = {"min", "max", "exclusiveMin", "exclusiveMax"}
_LITERALS = {"oneOf", "const"}
_COUNTS = {"minLength", "maxLength", "exactLength", "minItems", "maxItems"}
_INT_MIN, _INT_MAX = -(2**63), 2**63 - 1
_MAX_NESTING = 64
_BUILTIN_TYPES = {"ipv4", "ipv6", "cidr", "email", "uuid"}


def _unwritable(what: str, value: Any, where: str = "") -> SchemaValidationError:
    return SchemaValidationError(f"{what} {value!r} cannot be written as schema text{where}")


def _is_identifier(text: str) -> bool:
    return bool(_NAME.fullmatch(text)) and text.lower() not in _KEYWORDS and text not in ("struct", "List")


def _name(text: Any) -> str:
    if not isinstance(text, str) or not _is_identifier(text):
        raise _unwritable("the name", text)
    return text


def _type(text: Any) -> str:
    """A type as schema text, checked against the grammar's ``type`` rule without a trailing ``?``, which is
    written from the declaration's optional flag."""
    if not isinstance(text, str) or _type_end(text, 0, 0, False) != len(text):
        raise _unwritable("the type", text)
    return text


def _type_end(s: str, i: int, depth: int, element: bool) -> int:
    """Where a type that starts at ``i`` ends, or -1 when there is none. A list element may end with ``?``."""
    m = _NAME.match(s, i)
    if m is None:
        return -1
    if m.group() == "List":
        if depth >= _MAX_NESTING or not s.startswith("[", m.end()):
            return -1
        i = m.end()
        while True:
            i = _type_end(s, _spaces(s, i + 1), depth + 1, True)
            if i < 0:
                return -1
            i = _spaces(s, i)
            if not s.startswith("|", i):
                break
        if not s.startswith("]", i):
            return -1
        i += 1
    elif _is_identifier(m.group()):
        i = m.end()
    else:
        return -1
    return i + 1 if element and s.startswith("?", i) else i


def _spaces(s: str, i: int) -> int:
    while i < len(s) and s[i] in " \t":
        i += 1
    return i


def _base(type_text: str) -> str:
    """A field type's base type: the type itself for a primitive, List for a list, Str for a built-in custom type,
    and the empty string for a type whose base is not known here."""
    if type_text in ("Int", "Float", "Str", "Bool"):
        return type_text
    if type_text.startswith("List["):
        return "List"
    return "Str" if type_text in _BUILTIN_TYPES else ""


def _float_allowed(key: str, base: str) -> bool:
    """Whether a float literal can stand here (SPEC.md section 5.6): in a bound, whatever the field's type; in
    ``oneOf`` or ``const`` of a Float field, or of a custom type whose base type is not known; never in a length or
    item count, which takes a non-negative Int."""
    return key in _BOUNDS or (key in _LITERALS and base in ("Float", ""))


def _float_holds(value: int) -> bool:
    """Whether a binary64 float holds the integer exactly."""
    try:
        return int(float(value)) == value
    except OverflowError:
        return False


def _float_text(value: float) -> str:
    text = format(decimal.Decimal(repr(value)), "f")
    return text if "." in text else text + ".0"


def _value(value: Any, key: str, base: str, depth: int) -> str:
    """A constraint value as schema text, written so that it reads back as the same value."""
    where = f" in {key}"
    if isinstance(value, bool):
        return "true" if value else "false"
    if isinstance(value, int):
        if key in _COUNTS and value < 0:
            raise _unwritable("the number", value, where)
        if _INT_MIN <= value <= _INT_MAX:
            return str(value)
        if _float_allowed(key, base) and _float_holds(value):
            return f"{value}.0"
        raise _unwritable("the number", value, where)
    if isinstance(value, float):
        if not math.isfinite(value):
            raise _unwritable("the number", value, where)
        if _float_allowed(key, base):
            return _float_text(value)
        if value.is_integer():
            return _value(int(value), key, base, depth)
        raise _unwritable("the number", value, where)
    if isinstance(value, str):
        if "'" in value or any(
            (c < " " and c != "\t") or "\x7f" <= c <= "\x9f" or "\ud800" <= c <= "\udfff" for c in value
        ):
            raise _unwritable("the string", value)
        return f"'{value}'"
    if isinstance(value, (list, tuple)) and depth < _MAX_NESTING:
        return "[" + ", ".join(_value(v, key, base, depth + 1) for v in value) + "]"
    raise _unwritable("the value", value, where)
