"""Schema text to ``SchemaAST``, parsed by the Rust core without validation (SPEC.md section 5)."""

from typing import Any

from amino import _core

from .ast import FieldDefinition, FunctionDefinition, FunctionParameter, SchemaAST, SchemaType, StructDefinition

_PRIMITIVES: dict[str, SchemaType] = {
    "Int": SchemaType.INT,
    "Float": SchemaType.FLOAT,
    "Str": SchemaType.STR,
    "Bool": SchemaType.BOOL,
}


def type_text(ty: tuple, *, optional: bool = True) -> str:
    """A type as schema text writes it, from the core's ``("name", name, optional)`` or ``("list", elements,
    optional)``. With ``optional=False`` the trailing ``?`` is left off."""
    kind, inner, is_optional = ty
    text = inner if kind == "name" else "List[" + "|".join(type_text(e) for e in inner) + "]"
    return text + "?" if optional and is_optional else text


def _field(decl: tuple) -> FieldDefinition:
    _, name, ty, constraints = decl
    kind, inner, optional = ty
    values: dict[str, Any] = dict(constraints)
    if kind == "list":
        return FieldDefinition(
            name=name,
            schema_type=SchemaType.LIST,
            type_name="List",
            element_types=[type_text(e) for e in inner],
            constraints=values,
            optional=optional,
        )
    return FieldDefinition(
        name=name,
        schema_type=_PRIMITIVES.get(inner, SchemaType.CUSTOM),
        type_name=inner,
        constraints=values,
        optional=optional,
    )


def parse_schema(text: str) -> SchemaAST:
    """Parse schema text. Raises SchemaParseError. Validation (SPEC.md section 5.8) happens when an engine is built.

    A field of a struct or custom type has ``SchemaType.CUSTOM``; a list field has ``type_name`` ``"List"`` and its
    element types as schema text in ``element_types``.
    """
    ast = SchemaAST()
    for decl in _core.parse_schema(text):
        if decl[0] == "field":
            ast.fields.append(_field(decl))
        elif decl[0] == "struct":
            ast.structs.append(StructDefinition(name=decl[1], fields=[_field(f) for f in decl[2]]))
        else:
            _, name, params, result = decl
            ast.functions.append(
                FunctionDefinition(
                    name=name,
                    parameters=[
                        FunctionParameter(name=p, type_name=type_text(t, optional=False), optional=t[2])
                        for p, t in params
                    ],
                    return_type_name=type_text(result, optional=False),
                    return_optional=result[2],
                )
            )
    return ast


def type_names(ast: SchemaAST) -> set[str]:
    """Every type name the schema refers to, inside list types too."""
    names: set[str] = set()

    def visit(text: str) -> None:
        if text.endswith("?"):
            text = text[:-1]
        if text.startswith("List[") and text.endswith("]"):
            depth, start = 0, 5
            for i, ch in enumerate(text[5:-1], start=5):
                if ch == "[":
                    depth += 1
                elif ch == "]":
                    depth -= 1
                elif ch == "|" and depth == 0:
                    visit(text[start:i])
                    start = i + 1
            visit(text[start:-1])
        else:
            names.add(text)

    fields = [*ast.fields, *(f for s in ast.structs for f in s.fields)]
    for f in fields:
        if f.schema_type == SchemaType.LIST:
            for e in f.element_types:
                visit(e)
        else:
            names.add(f.type_name)
    for fn in ast.functions:
        for p in fn.parameters:
            visit(p.type_name)
        visit(fn.return_type_name)
    return names
