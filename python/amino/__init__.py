# amino/__init__.py
import pathlib
from collections.abc import Callable
from importlib.metadata import PackageNotFoundError
from importlib.metadata import version as _version

try:
    __version__ = _version("amino-lang")
except PackageNotFoundError:
    __version__ = "0.2.0"

from ._core import LANGUAGE_VERSION, Outcome
from .engine import Engine
from .errors import (
    AminoError,
    ConfigError,
    DecisionValidationError,
    EngineAlreadyFrozenError,
    OperatorConflictError,
    RuleEvaluationError,
    RuleParseError,
    SchemaParseError,
    SchemaValidationError,
    TypeMismatchError,
)
from .runtime.matcher import Diagnostic, MatchResult


def load_schema(
    source: str,
    *,
    funcs: dict[str, Callable] | None = None,
    rules_mode: str = "strict",
    decisions_mode: str = "loose",
    operators: str | list[str] = "standard",
) -> Engine:
    """Load schema from file path or raw schema text and return an Engine."""
    try:
        text = pathlib.Path(source).read_text(encoding="utf-8")
    except (OSError, ValueError):
        text = source
    return Engine(
        text,
        funcs=funcs,
        rules_mode=rules_mode,
        decisions_mode=decisions_mode,
        operators=operators,
    )


__all__ = [
    "LANGUAGE_VERSION",
    "AminoError",
    "ConfigError",
    "DecisionValidationError",
    "Diagnostic",
    "Engine",
    "EngineAlreadyFrozenError",
    "MatchResult",
    "OperatorConflictError",
    "Outcome",
    "RuleEvaluationError",
    "RuleParseError",
    "SchemaParseError",
    "SchemaValidationError",
    "TypeMismatchError",
    "__version__",
    "load_schema",
]
