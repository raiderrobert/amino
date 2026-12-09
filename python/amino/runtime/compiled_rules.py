"""Compiled rules container and execution."""

from typing import Any

from amino import _core
from amino.errors import DecisionValidationError

from .matcher import Matcher, MatchResult


class CompiledRules:
    """Rules compiled by one engine. Immutable: to change the rules, compile again and swap the reference."""

    def __init__(
        self,
        engine: _core.Engine,
        rules: list[tuple[Any, _core.Rule, dict]],
        match_config: dict | None = None,
    ):
        self._engine = engine
        self._rules = rules
        self._matcher = Matcher(match_config)
        self._metadata = {rule_id: raw for rule_id, _, raw in rules}

    def _load(self, decisions: list[dict[str, Any]]) -> tuple[_core.Records, list[list[str]]]:
        """Validate the decisions once. Returns them with each one's warnings. Raises DecisionValidationError for a
        decision strict mode rejects."""
        records = self._engine.load(decisions)
        warnings = []
        for paths, error in records.raw_reports():
            if error is not None:
                raise DecisionValidationError(error[1], code=error[0])
            warnings.append([_warning(path) for path in paths] if paths else [])
        return records, warnings

    def eval_single(self, decision: dict[str, Any]) -> MatchResult:
        return self.eval([decision])[0]

    def eval(self, decisions: list[dict[str, Any]]) -> list[MatchResult]:
        decisions = list(decisions)
        records, warnings = self._load(decisions)
        if self._matcher.needs_values:
            values = [[_value(o) for o in rule.outcomes(records)] for _, rule, _ in self._rules]
        else:
            values = [rule.filter(records) for _, rule, _ in self._rules]
        ids = [rule_id for rule_id, _, _ in self._rules]
        rows = list(zip(*values, strict=True)) if values else [() for _ in decisions]
        return [
            self._matcher.process(d.get("id"), list(zip(ids, row, strict=True)), self._metadata, w)
            for d, row, w in zip(decisions, rows, warnings, strict=True)
        ]

    def outcomes(self, decisions: list[dict[str, Any]]) -> list[dict[Any, _core.Outcome]]:
        """Each rule's outcome for each decision (SPEC.md section 9.7): a value, unknown, or an error with the code
        ``evaluation``. Returns one dict per decision, from rule id to Outcome."""
        decisions = list(decisions)
        records, _ = self._load(decisions)
        outcomes = [rule.outcomes(records) for _, rule, _ in self._rules]
        ids = [rule_id for rule_id, _, _ in self._rules]
        return [dict(zip(ids, (o[i] for o in outcomes), strict=True)) for i in range(len(decisions))]


def _value(outcome: _core.Outcome) -> Any:
    return outcome.value if outcome.kind == "value" else None


def _warning(path: str) -> str:
    return f"Field '{path}' is missing or does not conform to the schema, so it is treated as missing"
