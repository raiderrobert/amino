# amino/engine.py
import itertools
from collections.abc import Callable
from typing import Any, Literal, cast

from amino import _core
from amino.errors import (
    AminoError,
    ConfigError,
    EngineAlreadyFrozenError,
    OperatorConflictError,
    SchemaValidationError,
    TypeMismatchError,
)
from amino.expression import Expression
from amino.operators.registry import OperatorDef
from amino.rules.ast import from_tree
from amino.runtime.compiled_rules import CompiledRules
from amino.runtime.matcher import MatchResult
from amino.schema.ast import SchemaAST
from amino.schema.parser import parse_schema, type_names
from amino.schema.registry import SchemaRegistry
from amino.types.builtin import BUILTIN_TYPES, register_builtin_types
from amino.types.registry import TypeRegistry

_BASES = ("Str", "Int", "Float", "Bool")
_BUILTIN_LEVELS = {10: "left", 20: "left", 40: "none"}
_MAX_PROBED_TYPES = 4


class Engine:
    """One schema with its operator preset, registrations, and decision validation mode, run by the Rust core.

    Registration stays open until the first ``parse()``, ``compile()``, ``eval()``, ``export_schema()``, or
    ``freeze()``. Schema validation completes then, against the final set of custom types (SPEC.md section 5.7).
    A schema that no later registration could make valid, such as one with a duplicate name, is rejected at once.
    """

    def __init__(
        self,
        schema_text: str,
        *,
        funcs: dict[str, Callable] | None = None,
        rules_mode: str = "strict",
        decisions_mode: str = "loose",
        operators: "str | list[str]" = "standard",
    ):
        if decisions_mode not in ("strict", "loose"):
            raise ValueError(f"decisions_mode must be 'strict' or 'loose', got {decisions_mode!r}")
        self._text = schema_text
        self._ast = parse_schema(schema_text)
        self._preset = operators
        self._rules_mode = rules_mode
        self._decisions_mode = decisions_mode
        self._type_registry = TypeRegistry()
        register_builtin_types(self._type_registry)
        self._operators: list[OperatorDef] = []
        self._functions: dict[str, Callable] = dict(funcs or {})
        self._frozen = False
        self._schema: SchemaRegistry | None = None
        self._core: _core.Engine | None = None
        try:
            self._core = self._build()
        except SchemaValidationError as error:
            self._raise_unless_repairable(error)

    # ── Registration ──────────────────────────────────────────────────

    def _raise_unless_repairable(self, error: SchemaValidationError) -> None:
        """Raise a schema validation error unless registering the custom types the schema names but nobody has
        registered yet could fix it. Tries every base type for each, so only the errors those registrations cannot
        affect, such as a duplicate name, are raised now; the rest wait for registration to close. With more than
        four such names, only a duplicate name is raised now."""
        unknown = sorted(type_names(self._ast) - self._known_type_names())
        if not unknown:
            raise error
        if len(unknown) > _MAX_PROBED_TYPES:
            if _has_duplicate_names(self._ast):
                raise error
            return
        first: SchemaValidationError | None = None
        for bases in itertools.product(_BASES, repeat=len(unknown)):
            try:
                _core.Engine(
                    self._text,
                    operators=self._preset,
                    types=[(name, base, _accept) for name, base in zip(unknown, bases, strict=True)],
                )
                return
            except SchemaValidationError as e:
                first = first or e
            except ConfigError:
                raise error from None
        raise first or error

    def _known_type_names(self) -> set[str]:
        structs = {s.name for s in self._ast.structs}
        return {*_BASES, *structs, *self._type_registry.registered_names()}

    def _check_frozen(self) -> None:
        if self._frozen:
            raise EngineAlreadyFrozenError("Registration is closed: the engine has parsed, compiled, or exported")

    def add_function(self, name: str, fn: Callable) -> None:
        self._check_frozen()
        self._functions[name] = fn
        self._core = None

    def register_type(self, name: str, base: str, validator: Callable) -> None:
        """Register a custom type (SPEC.md section 5.7). Raises SchemaValidationError, with the code ``config``, for a
        base type that is not a primitive type, or a name that cannot be a custom type or is one already, including a
        built-in such as ``email``."""
        self._check_frozen()
        if base not in _BASES:
            raise SchemaValidationError(f"Base type must be Str/Int/Float/Bool, got '{base}'", code="config")
        try:
            _core.check_custom_type(name, self._type_registry.registered_names())
        except AminoError as e:
            raise SchemaValidationError(e.message, code=e.code) from None
        self._type_registry.register_type(name, base, validator)
        self._core = None

    def register_operator(
        self,
        *,
        symbol: str | None = None,
        keyword: str | None = None,
        kind: str = "infix",
        fn: Callable,
        binding_power: int,
        associativity: str | None = None,
        input_types: tuple[str, ...] = ("*", "*"),
        return_type: str = "Bool",
    ) -> None:
        """Register a custom operator (SPEC.md section 6.5). Raises OperatorConflictError for a registration the
        spec forbids, such as a second definition with the same input types or a kind other than ``infix`` or
        ``prefix``, and ConfigError, a ValueError, for a definition the core cannot take: no input types or the ``*``
        wildcard, an unknown associativity, or a binding power that is not a positive integer.

        Without ``associativity``, an infix operator takes the associativity of the operators already at its
        binding power, such as ``none`` at 40 with the comparisons, and is otherwise left-associative.
        """
        self._check_frozen()
        if associativity is None:
            associativity = self._level_associativity(binding_power) if kind != "prefix" else "left"
        op = OperatorDef(
            symbol=symbol,
            keyword=keyword,
            kind=kind,
            fn=fn,
            binding_power=binding_power,
            associativity=associativity,
            input_types=input_types,
            return_type=return_type,
        )
        _core.check_operator(_spec(op), [_spec(e) for e in self._operators])
        if "*" in (*op.input_types, op.return_type):
            raise ConfigError(
                "operator input types must name types, as in schema text; the '*' wildcard is not supported"
            )
        for e in self._operators:
            same_place = (e.kind == "prefix") == (op.kind == "prefix")
            if e.token == op.token and same_place and e.input_types == op.input_types:
                raise OperatorConflictError(
                    f"Operator '{op.token}' with input_types {op.input_types} already registered",
                    code="operator_conflict",
                )
        self._operators.append(op)
        self._core = None

    def _level_associativity(self, binding_power: int) -> str:
        for e in self._operators:
            if e.kind != "prefix" and e.binding_power == binding_power:
                return e.associativity
        return _BUILTIN_LEVELS.get(binding_power, "left")

    def freeze(self) -> None:
        """Close registration and finish validating the schema. The first parse(), compile(), eval(), or
        export_schema() does this too. Raises SchemaValidationError for an invalid schema."""
        if self._core is None:
            self._core = self._build()
        self._frozen = True

    def _build(self) -> _core.Engine:
        return _core.Engine(
            self._text,
            operators=self._preset,
            mode="strict" if self._decisions_mode == "strict" else "loose",
            types=[(t.name, t.base, t.validator) for t in self._type_registry.all() if t.name not in BUILTIN_TYPES],
            custom_operators=[(_spec(op), op.fn) for op in self._operators],
            functions=self._functions,
        )

    def _frozen_core(self) -> _core.Engine:
        self.freeze()
        assert self._core is not None
        return self._core

    # ── Compilation ───────────────────────────────────────────────────

    def parse(self, text: str) -> Expression:
        """Parse and type-check one expression against the schema.

        Freezes the engine, since operator resolution happens here. The
        returned ``Expression`` can be handed to any backend.
        """
        core = self._frozen_core()
        nodes, return_type = core.tree(text)
        ast = from_tree(nodes, return_type, [op.fn for op in self._operators])
        if self._schema is None:
            self._schema = SchemaRegistry(
                self._ast, known_custom_types=self._type_registry.registered_names(), export=core.export
            )
        return Expression(ast=ast, schema=self._schema, types=self._type_registry)

    def compile(self, rules: list[dict[str, Any]], match: dict | None = None) -> CompiledRules:
        """Compile rules for evaluation. Raises TypeMismatchError for a rule whose type cannot match (SPEC.md
        section 9.8); in score mode a rule may also be an Int or Float, whose value adds to the score."""
        core = self._frozen_core()
        score = (match or {}).get("mode", "all") == "score"
        compiled: list[tuple[Any, _core.Rule, dict[str, Any]]] = []
        for raw in rules:
            rule = core.compile(raw["rule"])
            if rule.type != "Bool" and not (score and self._scorable(rule.type)):
                allowed = "Bool, Int, or Float" if score else "Bool"
                raise TypeMismatchError(
                    f"rule {raw['id']!r} has type {rule.type}, and a rule here must be {allowed}",
                    code="type_mismatch",
                )
            compiled.append((raw["id"], rule, raw))
        return CompiledRules(core, compiled, match_config=match)

    def _scorable(self, type_name: str) -> bool:
        return type_name in ("Int", "Float") or self._type_registry.get_base(type_name) in ("Int", "Float")

    def eval(
        self,
        rules: list[dict[str, Any]],
        decision: dict[str, Any],
        match: dict | None = None,
    ) -> MatchResult:
        compiled = self.compile(rules, match)
        return compiled.eval_single(decision)

    def export_schema(self) -> str:
        """The schema as schema text (SPEC.md section 5.10). Freezes the engine."""
        return self._frozen_core().export()


def _has_duplicate_names(ast: SchemaAST) -> bool:
    names = [d.name for d in (*ast.fields, *ast.structs, *ast.functions)]
    fields = [[f.name for f in s.fields] for s in ast.structs]
    return any(len(set(group)) != len(group) for group in (names, *fields))


def _accept(_value: object) -> bool:
    return True


def _spec(op: OperatorDef) -> _core.OperatorSpec:
    fixity = cast("Literal['prefix', 'left', 'right', 'none']", op.fixity)
    return _core.OperatorSpec(op.token, fixity, op.binding_power, op.input_types, op.return_type)
