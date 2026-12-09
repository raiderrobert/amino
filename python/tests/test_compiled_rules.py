import amino
from amino.runtime.compiled_rules import CompiledRules

SCHEMA = "score: Int\nname: Str"


def _make_compiled(rules: list[dict], match: dict | None = None) -> CompiledRules:
    return amino.load_schema(SCHEMA).compile(rules, match)


def test_eval_single_all_mode():
    cr = _make_compiled(
        [
            {"id": "r1", "rule": "score > 400"},
            {"id": "r2", "rule": "name = 'alice'"},
        ]
    )
    result = cr.eval_single({"score": 500, "name": "bob"})
    assert "r1" in result.matched
    assert "r2" not in result.matched


def test_eval_single_first_mode():
    cr = _make_compiled(
        [
            {"id": "r1", "rule": "score > 400", "ordering": 2},
            {"id": "r2", "rule": "score > 100", "ordering": 1},
        ],
        match={"mode": "first", "key": "ordering", "order": "asc"},
    )
    result = cr.eval_single({"score": 500, "name": "x"})
    assert result.matched == ["r2"]


def test_eval_batch():
    cr = _make_compiled([{"id": "r1", "rule": "score > 400"}])
    results = cr.eval([{"score": 500}, {"score": 200}])
    assert "r1" in results[0].matched
    assert "r1" not in results[1].matched


def test_eval_batch_keeps_decision_ids():
    cr = _make_compiled([{"id": "r1", "rule": "score > 400"}])
    results = cr.eval([{"id": 7, "score": 500, "name": "a"}, {"id": 8, "score": 1, "name": "b"}])
    assert [r.id for r in results] == [7, 8]


def test_warnings_from_loose_validation():
    cr = _make_compiled([{"id": "r1", "rule": "score > 0"}])
    result = cr.eval_single({"score": "not-an-int"})  # wrong type, loose mode
    assert result.warnings  # validator added a warning


def test_outcomes_report_unknown_and_error():
    engine = amino.load_schema("score: Int?\nboom: (x: Int) -> Int", funcs={"boom": lambda x: 1 // 0})
    cr = engine.compile([{"id": "plain", "rule": "score > 1"}, {"id": "boom", "rule": "boom(score) > 0"}])
    first, second = cr.outcomes([{"score": 5}, {}])
    assert first["plain"] == amino.Outcome("value", True, None, None)
    assert first["boom"].kind == "error" and first["boom"].code == "evaluation"
    assert "ZeroDivisionError" in (first["boom"].message or "")
    assert second["plain"].kind == "unknown" and second["boom"].kind == "unknown"
