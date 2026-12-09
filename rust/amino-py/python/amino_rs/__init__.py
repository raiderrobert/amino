"""A thin Python wrapper over amino-core, the Rust reference implementation of the Amino language.

Not published. A later phase moves the `amino` package's internals onto this extension.

Results and errors carry the codes of SPEC.md section 11. Offsets count Unicode scalar values.
"""

from __future__ import annotations

from collections.abc import Iterable, Mapping, Sequence
from typing import Any, Literal, NamedTuple

from . import _native

__all__ = [
    "LANGUAGE_VERSION",
    "AminoError",
    "Engine",
    "Outcome",
    "RecordReport",
    "Records",
    "Rule",
    "Validation",
]

LANGUAGE_VERSION: str = _native.LANGUAGE_VERSION


class AminoError(Exception):
    """An error with a code from SPEC.md section 11."""

    def __init__(self, code: str, message: str, offset: int | None = None) -> None:
        super().__init__(message)
        self.code = code
        self.message = message
        self.offset = offset


class Validation(NamedTuple):
    """The result of validating an expression: its type, or the error that rejected it."""

    ok: bool
    type: str | None
    code: str | None
    message: str | None
    offset: int | None


class RecordReport(NamedTuple):
    """What record validation reported (SPEC.md section 8.5).

    In loose mode, `warnings` lists the field paths made missing, each a warning with the code
    `record_validation`. In strict mode, a record that does not conform has `ok` false, that code, and a message.
    """

    ok: bool
    warnings: list[str]
    code: str | None
    message: str | None


class Outcome(NamedTuple):
    """An expression's outcome for one record (SPEC.md section 9.7).

    `kind` is "value" (with `value`), "unknown", "error" (code "evaluation"), or "rejected" (code
    "record_validation", for a record strict mode rejected).
    """

    kind: Literal["value", "unknown", "error", "rejected"]
    value: bool | int | float | str | None
    code: str | None
    message: str | None


_CODES = {"error": "evaluation", "rejected": "record_validation"}


def _report(raw: tuple[list[str] | None, tuple[str, str] | None]) -> RecordReport:
    warnings, error = raw
    if error is None:
        return RecordReport(True, warnings or [], None, None)
    return RecordReport(False, [], error[0], error[1])


def _call(fn: Any, *args: Any) -> Any:
    try:
        return fn(*args)
    except _native.NativeError as e:
        raise AminoError(*e.args) from None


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


class Engine:
    """One schema with its operator preset, limits, and record validation mode."""

    __slots__ = ("_native",)

    def __init__(
        self,
        schema: str,
        *,
        operators: Literal["standard", "minimal"] | Sequence[str] = "standard",
        max_length: int = 10_000,
        max_depth: int = 100,
        mode: Literal["loose", "strict"] = "loose",
    ) -> None:
        ops = operators if isinstance(operators, str) else list(operators)
        self._native = _call(_native.Engine, schema, ops, max_length, max_depth, mode == "strict")

    def validate(self, text: str) -> Validation:
        """Parse and type-check an expression without raising."""
        ok, first, message, offset = self._native.check(text)
        if ok:
            return Validation(True, first, None, None, None)
        return Validation(False, None, first, message, offset)

    def validate_record(self, record: Mapping[str, Any]) -> RecordReport:
        """Validate one record in the engine's mode."""
        return _report(_call(self._native.validate_record, record))

    def load(self, records: Iterable[Mapping[str, Any]]) -> Records:
        """Validate records once, for evaluation by many rules with Rule.filter and Rule.outcomes."""
        return Records(_call(self._native.load, records))

    def compile(self, text: str) -> Rule:
        """Compile an expression for evaluation. Raises AminoError."""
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

        Raises AminoError "type_mismatch" for an expression whose type is not Bool, and "config" for records
        another engine loaded.
        """
        return _call(self._native.filter, _records(records))

    def outcomes(self, records: Iterable[Mapping[str, Any]] | Records) -> list[Outcome]:
        """Each record's outcome, for an expression of any type."""
        raw = _call(self._native.outcomes, _records(records))
        return [Outcome(kind, value, _CODES.get(kind), message) for kind, value, message in raw]

    def matches(self, record: Mapping[str, Any]) -> bool:
        return self.filter((record,))[0]
