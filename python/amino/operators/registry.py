import dataclasses
from collections.abc import Callable

from amino.errors import ConfigError, OperatorConflictError


@dataclasses.dataclass
class OperatorDef:
    """A custom operator registration (SPEC.md section 6.5). ``fn`` is its implementation."""

    fn: Callable | None
    binding_power: int
    symbol: str | None = None
    keyword: str | None = None
    kind: str = "infix"
    associativity: str = "left"
    input_types: tuple[str, ...] = ("*", "*")
    return_type: str = "Bool"

    def __post_init__(self):
        """Raises OperatorConflictError for a fixity other than infix or prefix (SPEC.md section 6.5), and ConfigError,
        which is a ValueError too, for another definition the core cannot take."""
        if bool(self.symbol) == bool(self.keyword):
            raise ConfigError("OperatorDef requires exactly one of symbol or keyword")
        if self.kind not in ("infix", "prefix"):
            raise OperatorConflictError(
                f"an operator's fixity must be 'infix' or 'prefix', got {self.kind!r}", code="operator_conflict"
            )
        if self.associativity not in ("left", "right", "none"):
            raise ConfigError(f"associativity must be 'left', 'right', or 'none', got {self.associativity!r}")
        if isinstance(self.binding_power, bool) or not isinstance(self.binding_power, int):
            raise ConfigError(f"binding power must be a positive integer, got {self.binding_power!r}")
        if not 0 < self.binding_power <= 0xFFFFFFFF:
            raise ConfigError(f"binding power must be a positive integer, got {self.binding_power!r}")
        self.input_types = tuple(self.input_types)

    @property
    def token(self) -> str:
        return self.symbol or self.keyword  # type: ignore[return-value]

    @property
    def fixity(self) -> str:
        """The core's fixity: ``prefix``, or the associativity of an infix operator."""
        return "prefix" if self.kind == "prefix" else self.associativity
