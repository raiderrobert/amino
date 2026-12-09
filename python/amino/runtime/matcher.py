"""Pattern matching and result handling."""

import dataclasses
from typing import Any, NamedTuple


class Diagnostic(NamedTuple):
    """A problem loose decision validation found (SPEC.md section 8.5): a field it made missing, with the code
    ``record_validation``."""

    code: str
    field: str
    message: str


@dataclasses.dataclass
class MatchResult:
    id: Any
    matched: list[str] = dataclasses.field(default_factory=list)
    excluded: list[str] = dataclasses.field(default_factory=list)
    score: float | None = None
    warnings: list[str] = dataclasses.field(default_factory=list)
    diagnostics: list[Diagnostic] = dataclasses.field(default_factory=list)


class Matcher:
    """Combines the rules' values for one decision by match mode.

    A rule matches only when its value is ``True`` (SPEC.md section 9.8); ``None`` stands for unknown and error. In
    score mode a ``True`` adds 1 and an ``int`` or ``float`` value adds itself.
    """

    def __init__(self, config: dict[str, Any] | None = None):
        cfg = config or {}
        self._mode = cfg.get("mode", "all")
        self._key = cfg.get("key")
        self._order = cfg.get("order", "asc")
        self._aggregate = cfg.get("aggregate", "sum")
        self._threshold = cfg.get("threshold")

    @property
    def needs_values(self) -> bool:
        """Whether the mode uses the rules' values, and not only whether each matched."""
        return self._mode == "score"

    def process(
        self,
        decision_id: Any,
        rule_results: list[tuple[Any, Any]],
        metadata: dict[Any, dict],
        warnings: list[str],
    ) -> MatchResult:
        if self._mode == "all":
            matched = [rid for rid, val in rule_results if val is True]
            return MatchResult(id=decision_id, matched=matched, warnings=list(warnings))

        if self._mode == "first":
            matched = [rid for rid, val in rule_results if val is True]
            if not matched:
                return MatchResult(id=decision_id, matched=[], warnings=list(warnings))
            if self._key:
                matched = sorted(
                    matched,
                    key=lambda rid: metadata.get(rid, {}).get(self._key, float("inf")),
                    reverse=(self._order == "desc"),
                )
            return MatchResult(id=decision_id, matched=[matched[0]], warnings=list(warnings))

        if self._mode == "inverse":
            excluded = [rid for rid, val in rule_results if val is not True]
            return MatchResult(id=decision_id, excluded=excluded, warnings=list(warnings))

        if self._mode == "score":
            total = 0.0
            for _rid, val in rule_results:
                if isinstance(val, bool):
                    total += 1.0 if val else 0.0
                elif isinstance(val, (int, float)):
                    total += float(val)
            result = MatchResult(id=decision_id, score=total, warnings=list(warnings))
            if self._threshold is not None and total >= self._threshold:
                result.matched = [rid for rid, val in rule_results if val is True]
            return result

        raise ValueError(f"Unknown match mode: {self._mode!r}")
