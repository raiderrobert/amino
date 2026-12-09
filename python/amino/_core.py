"""A thin layer over the native extension, shaped like SPEC.md rather than like the public API.

The public API in ``amino.engine`` is built on it, and the repository's binding checks in ``rust/`` compare it with the
Rust core directly. Errors are the classes of ``amino.errors``, with the codes of SPEC.md section 11. Offsets count
Unicode scalar values.
"""

from __future__ import annotations

from collections.abc import Callable, Iterable, Mapping, Sequence
from typing import Any, Literal, NamedTuple, TypeVar

from . import _native
from .errors import error_for

__all__ = [
    "LANGUAGE_VERSION",
    "Engine",
    "OperatorSpec",
    "Outcome",
    "RecordReport",
    "Records",
    "Rule",
    "Validation",
    "builtin_type_accepts",
    "check_custom_type",
    "check_operator",
    "parse_schema",
]

LANGUAGE_VERSION: str = _native.LANGUAGE_VERSION

T = TypeVar("T")


class Validation(NamedTuple):
    """The result of validating an expression: its type, or the error that rejected it."""

    ok: bool
    type: str | None
    code: str | None
    message: str | None
    offset: int | None


class RecordReport(NamedTuple):
    """What record validation reported (SPEC.md section 8.5).

    In loose mode, ``warnings`` lists the field paths made missing, each a warning with the code
    ``record_validation``. In strict mode, a record that does not conform has ``ok`` false, that code, a message, and
    in ``paths`` the field paths that did not conform.
    """

    ok: bool
    warnings: list[str]
    code: str | None
    message: str | None
    paths: list[str]


class Outcome(NamedTuple):
    """An expression's outcome for one record (SPEC.md section 9.7).

    ``kind`` is "value" (with ``value``), "unknown", "error" (code "evaluation"), or "rejected" (code
    "record_validation", for a record strict mode rejected).
    """

    kind: Literal["value", "unknown", "error", "rejected"]
    value: bool | int | float | str | None
    code: str | None
    message: str | None


class OperatorSpec(NamedTuple):
    """A custom operator definition (SPEC.md section 6.5), with each type written as in schema text."""

    token: str
    fixity: Literal["prefix", "left", "right", "none"]
    binding_power: int
    input_types: tuple[str, ...]
    result_type: str

    def native(self) -> tuple[str, str, int, list[str], str]:
        return (self.token, self.fixity, self.binding_power, list(self.input_types), self.result_type)


_CODES = {"error": "evaluation", "rejected": "record_validation"}


RawReport = tuple[list[str] | None, tuple[str, str, list[str]] | None]


def _report(raw: RawReport) -> RecordReport:
    warnings, error = raw
    if error is None:
        return RecordReport(True, warnings or [], None, None, [])
    return RecordReport(False, [], error[0], error[1], error[2])


def _call(fn: Callable[..., T], *args: Any, **kwargs: Any) -> T:
    try:
        return fn(*args, **kwargs)
    except _native.NativeError as e:
        raise error_for(*e.args) from None


def parse_schema(text: str) -> list[tuple]:
    """Parse schema text without validating it. See ``amino.schema.parser`` for the shape of the result."""
    return _call(_native.parse_schema, text)


def check_custom_type(name: str, existing: Iterable[str]) -> None:
    """Raise AminoError "config" unless SPEC.md section 5.7 lets ``name`` be registered as a custom type."""
    _call(_native.check_custom_type, name, list(existing))


def check_operator(definition: OperatorSpec, earlier: Iterable[OperatorSpec]) -> None:
    """Raise unless SPEC.md section 6.5 lets ``definition`` be registered after ``earlier``.

    Checks what does not need the schema; the engine checks the types when it is built.
    """
    _call(_native.check_operator, definition.native(), [d.native() for d in earlier])


def builtin_type_accepts(name: str, value: object) -> bool:
    """Whether ``value`` conforms to the built-in custom type ``name`` (SPEC.md section 5.7)."""
    return _native.builtin_type_accepts(name, value)


class Records:
    """Records validated once by Engine.load, bound to that engine."""

    __slots__ = ("_native",)

    def __init__(self, native: Any) -> None:
        self._native = native

    def __len__(self) -> int:
        return len(self._native)

    def reports(self) -> list[RecordReport]:
        """What validation reported for each record."""
        return [_report(r) for r in self._native.reports()]

    def raw_reports(self) -> list[RawReport]:
        """What validation reported for each record, as the extension returns it: ``(warnings, None)``, or ``(None,
        (code, message, paths))`` for a record strict mode rejected."""
        return self._native.reports()


class Engine:
    """One schema with its operator preset, limits, record validation mode, and registrations."""

    __slots__ = ("_native",)

    def __init__(
        self,
        schema: str,
        *,
        operators: Literal["standard", "minimal"] | Sequence[str] = "standard",
        max_length: int = 10_000,
        max_depth: int = 100,
        mode: Literal["loose", "strict"] = "loose",
        types: Sequence[tuple[str, str, Callable[[Any], object]]] = (),
        custom_operators: Sequence[tuple[OperatorSpec, Callable[..., Any] | None]] = (),
        functions: Mapping[str, Callable[..., Any]] | None = None,
    ) -> None:
        ops = operators if isinstance(operators, str) else list(operators)
        self._native = _call(
            _native.Engine,
            schema,
            ops,
            max_length,
            max_depth,
            mode == "strict",
            list(types),
            [(spec.native(), fn) for spec, fn in custom_operators],
            dict(functions or {}),
        )

    def validate(self, text: str) -> Validation:
        """Parse and type-check an expression without raising."""
        ok, first, message, offset = self._native.check(text)
        if ok:
            return Validation(True, first, None, None, None)
        return Validation(False, None, first, message, offset)

    def tree(self, text: str) -> tuple[list[tuple], str]:
        """Parse and type-check an expression, and return its checked tree in post-order and its result type."""
        return _call(self._native.tree, text)

    def export(self) -> str:
        """Schema text that denotes the engine's schema (SPEC.md section 5.10)."""
        return self._native.export()

    def validate_record(self, record: Mapping[str, Any]) -> RecordReport:
        """Validate one record in the engine's mode."""
        return _report(_call(self._native.validate_record, record))

    def load(self, records: Iterable[Mapping[str, Any]]) -> Records:
        """Validate records once, for evaluation by many rules with Rule.filter and Rule.outcomes."""
        return Records(_call(self._native.load, records))

    def compile(self, text: str) -> Rule:
        """Compile an expression for evaluation."""
        return Rule(_call(self._native.compile, text))


def _records(records: Iterable[Mapping[str, Any]] | Records) -> Any:
    return records._native if isinstance(records, Records) else records


class Rule:
    """A compiled expression."""

    __slots__ = ("_native",)

    def __init__(self, native: Any) -> None:
        self._native = native

    @property
    def type(self) -> str:
        return self._native.result_type

    def filter(self, records: Iterable[Mapping[str, Any]] | Records) -> list[bool]:
        """Validate each record, or take records from Engine.load, and report whether the expression matches it.

        Raises TypeMismatchError for an expression whose type is not Bool, and AminoError "config" for records
        another engine loaded.
        """
        return _call(self._native.filter, _records(records))

    def outcomes(self, records: Iterable[Mapping[str, Any]] | Records) -> list[Outcome]:
        """Each record's outcome, for an expression of any type."""
        raw = _call(self._native.outcomes, _records(records))
        return [Outcome(kind, value, _CODES.get(kind), message) for kind, value, message in raw]

    def matches(self, record: Mapping[str, Any]) -> bool:
        return self.filter((record,))[0]
