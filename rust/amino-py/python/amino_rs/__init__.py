"""A thin Python wrapper over amino-core, the Rust reference implementation of the Amino language.

Not published. A later phase moves the `amino` package's internals onto this extension.

Results and errors carry the codes of SPEC.md section 11. Offsets count Unicode scalar values.
"""

from __future__ import annotations

from collections.abc import Iterable, Mapping, Sequence
from typing import Any, Literal, NamedTuple

from . import _native

__all__ = ["LANGUAGE_VERSION", "AminoError", "Engine", "Records", "Rule", "Validation"]

LANGUAGE_VERSION: str = _native.LANGUAGE_VERSION
Records = _native.Records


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
        try:
            self._native = _native.Engine(schema, ops, max_length, max_depth, mode == "strict")
        except _native.NativeError as e:
            raise AminoError(*e.args) from None

    def validate(self, text: str) -> Validation:
        """Parse and type-check an expression without raising."""
        ok, first, message, offset = self._native.check(text)
        if ok:
            return Validation(True, first, None, None, None)
        return Validation(False, None, first, message, offset)

    def load(self, records: Iterable[Mapping[str, Any]]) -> Records:
        """Validate records once, for evaluation by many rules with Rule.filter."""
        try:
            return self._native.load(records)
        except _native.NativeError as e:
            raise AminoError(*e.args) from None

    def compile(self, text: str) -> Rule:
        """Compile an expression for evaluation. Raises AminoError."""
        try:
            return Rule(self._native.compile(text))
        except _native.NativeError as e:
            raise AminoError(*e.args) from None


class Rule:
    """A compiled expression."""

    __slots__ = ("_native",)

    def __init__(self, native: Any) -> None:
        self._native = native

    @property
    def type(self) -> str:
        return self._native.result_type

    def filter(self, records: Iterable[Mapping[str, Any]] | Records) -> list[bool]:
        """Validate each record, or take records from Engine.load, and report whether the expression matches it."""
        try:
            return self._native.filter(records)
        except _native.NativeError as e:
            raise AminoError(*e.args) from None

    def outcomes(self, records: Iterable[Mapping[str, Any]] | Records) -> list[str]:
        """Each record's outcome: "true", "false", "unknown", "error", or "rejected" by strict validation."""
        try:
            return self._native.outcomes(records)
        except _native.NativeError as e:
            raise AminoError(*e.args) from None

    def matches(self, record: Mapping[str, Any]) -> bool:
        return self.filter((record,))[0]
