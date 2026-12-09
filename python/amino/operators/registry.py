import dataclasses
from collections.abc import Callable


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
        if bool(self.symbol) == bool(self.keyword):
            raise ValueError("OperatorDef requires exactly one of symbol or keyword")
        if self.kind not in ("infix", "prefix", "postfix"):
            raise ValueError(f"kind must be 'infix' or 'prefix', got {self.kind!r}")
        if self.associativity not in ("left", "right", "none"):
            raise ValueError(f"associativity must be 'left', 'right', or 'none', got {self.associativity!r}")
        self.input_types = tuple(self.input_types)

    @property
    def token(self) -> str:
        return self.symbol or self.keyword  # type: ignore[return-value]

    @property
    def fixity(self) -> str:
        """The core's fixity: ``prefix``, or the associativity of an infix operator."""
        return "prefix" if self.kind == "prefix" else self.associativity
