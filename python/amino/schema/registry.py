from .ast import FieldDefinition, FunctionDefinition, SchemaAST


class SchemaRegistry:
    """Looks up a parsed schema's fields by path and its functions by name. The core validates the schema."""

    def __init__(self, ast: SchemaAST, known_custom_types: set[str] | None = None):
        self._ast = ast
        self._custom = set(known_custom_types or ())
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
