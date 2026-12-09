import decimal
from collections.abc import Callable
from typing import Any

from .ast import FieldDefinition, FunctionDefinition, SchemaAST, SchemaType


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
        self._fields: dict[str, FieldDefinition] = {}
        self._index()

    def _index(self) -> None:
        for f in self._ast.fields:
            self._fields[f.name] = f
            if f.type_name in self._struct_map:
                self._index_struct(f.name, f.type_name, {f.type_name})

    def _index_struct(self, prefix: str, struct_name: str, seen: set[str]) -> None:
        for f in self._struct_map[struct_name].fields:
            key = f"{prefix}.{f.name}"
            self._fields[key] = f
            if f.type_name in self._struct_map and f.type_name not in seen:
                self._index_struct(key, f.type_name, seen | {f.type_name})

    def get_field(self, path: str) -> FieldDefinition | None:
        return self._fields.get(path)

    def get_function(self, name: str) -> FunctionDefinition | None:
        """Return the FunctionDefinition for name, or None."""
        return next((f for f in self._ast.functions if f.name == name), None)

    def is_struct(self, type_name: str) -> bool:
        return type_name in self._struct_map

    def known_type_names(self) -> set[str]:
        return {"Int", "Float", "Str", "Bool"} | set(self._struct_map) | self._custom

    def export_schema(self) -> str:
        """The schema as schema text (SPEC.md section 5.10): structs, then fields, then functions, one per line."""
        if self._export is not None:
            return self._export()
        lines = [f"struct {s.name} {{ {', '.join(_field(f) for f in s.fields)} }}" for s in self._ast.structs]
        lines.extend(_field(f) for f in self._ast.fields)
        for fn in self._ast.functions:
            params = ", ".join(f"{p.name}: {p.type_name}{'?' if p.optional else ''}" for p in fn.parameters)
            lines.append(f"{fn.name}: ({params}) -> {fn.return_type_name}{'?' if fn.return_optional else ''}")
        return "\n".join(lines)


def _field(f: FieldDefinition) -> str:
    ty = f"List[{'|'.join(f.element_types)}]" if f.schema_type == SchemaType.LIST else f.type_name
    text = f"{f.name}: {ty}{'?' if f.optional else ''}"
    if f.constraints:
        text += " {" + ", ".join(f"{k}: {_literal(v)}" for k, v in f.constraints.items()) + "}"
    return text


def _literal(value: Any) -> str:
    if isinstance(value, bool):
        return "true" if value else "false"
    if isinstance(value, int):
        return str(value)
    if isinstance(value, float):
        text = format(decimal.Decimal(repr(value)), "f")
        return text if "." in text else text + ".0"
    if isinstance(value, list):
        return "[" + ", ".join(_literal(v) for v in value) + "]"
    return f"'{value}'"
