"""Tests for the release checks in scripts/, against API responses recorded from GitHub and PyPI.

The files in recorded/ are responses GitHub returned, unauthenticated, for this repository and for two public
repositories with release environments and tag rulesets: astral-sh/uv's tag rulesets and pypa/pip's `PyPI`
environment. The settings docs/releasing.md requires do not exist anywhere yet, so the passing cases start from
those recorded responses and change only the fields the runbook sets.

Run: python3 -I -m unittest discover -s scripts/tests
"""

import copy
import hashlib
import importlib.util
import json
import tempfile
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
RECORDED = HERE / "recorded"
REPO = "raiderrobert/amino"


def load(name: str):
    spec = importlib.util.spec_from_file_location(name, HERE.parent / f"{name}.py")
    assert spec is not None and spec.loader is not None
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


protection = load("check_release_protection")
pypi = load("check_pypi_files")


def recorded(name: str) -> object:
    return json.loads((RECORDED / name).read_text(encoding="utf-8"))


def rulesets_path(page: int = 1) -> str:
    return f"/repos/{REPO}/rulesets?targets=tag&includes_parents=true&per_page=100&page={page}"


def policies_path(environment: str, page: int = 1) -> str:
    return f"/repos/{REPO}/environments/{environment}/deployment-branch-policies?per_page=100&page={page}"


class FakeApi:
    """Answers API paths from a dict, and None, as for a 404, for any other path."""

    def __init__(self, responses: dict[str, object]) -> None:
        self.responses = responses
        self.asked: list[str] = []

    def __call__(self, path: str) -> object:
        self.asked.append(path)
        return copy.deepcopy(self.responses.get(path))


def documented_ruleset(ruleset_id: int = 1) -> dict:
    """The tag ruleset docs/releasing.md describes, in the shape of a recorded ruleset."""
    ruleset = recorded("uv-ruleset-14390475.json")
    assert isinstance(ruleset, dict)
    ruleset.update(
        id=ruleset_id,
        name="Release tags",
        source_type="Repository",
        source=REPO,
        conditions={"ref_name": {"include": ["refs/tags/v*", "refs/tags/go/v*"], "exclude": []}},
        rules=[{"type": t} for t in ("creation", "update", "deletion", "non_fast_forward")],
        current_user_can_bypass="never",
    )
    return ruleset


def summary(ruleset: dict) -> dict:
    return {k: ruleset[k] for k in ("id", "name", "target", "source_type", "source", "enforcement")}


def documented_environment(name: str) -> dict:
    """An environment set as docs/releasing.md describes, in the shape of pypa/pip's recorded environment."""
    environment = recorded("pip-environment-PyPI.json")
    assert isinstance(environment, dict)
    environment["name"] = name
    environment["can_admins_bypass"] = False
    for rule in environment["protection_rules"]:
        if rule["type"] == "required_reviewers":
            rule["prevent_self_review"] = False
            rule["reviewers"] = [{"type": "User", "reviewer": {"login": "raiderrobert", "id": 1, "type": "User"}}]
    return environment


def documented_policies() -> dict:
    policies = recorded("pip-environment-PyPI-policies.json")
    assert isinstance(policies, dict)
    policies["branch_policies"][0]["name"] = "v*"
    return policies


def documented_responses() -> dict[str, object]:
    ruleset = documented_ruleset()
    responses: dict[str, object] = {rulesets_path(): [summary(ruleset)], f"/repos/{REPO}/rulesets/1": ruleset}
    for name in ("pypi", "npm"):
        responses[f"/repos/{REPO}/environments/{name}"] = documented_environment(name)
        responses[policies_path(name)] = documented_policies()
    return responses


def problems(responses: dict[str, object]) -> list[str]:
    return protection.problems(FakeApi(responses), REPO, "raiderrobert")


class ProtectionTests(unittest.TestCase):
    def test_the_repository_as_recorded_has_none_of_the_settings(self) -> None:
        found = problems({rulesets_path(): recorded("amino-tag-rulesets.json")})
        self.assertEqual(
            found,
            [
                "no active tag ruleset includes refs/tags/v*",
                "no active tag ruleset includes refs/tags/go/v*",
                "the environment pypi does not exist",
                "the environment npm does not exist",
            ],
        )

    def test_recorded_tag_rulesets_without_restricted_creation_fall_short(self) -> None:
        responses = documented_responses()
        responses[rulesets_path()] = recorded("uv-tag-rulesets.json")
        for ruleset_id in (14390475, 14390571):
            responses[f"/repos/{REPO}/rulesets/{ruleset_id}"] = recorded(f"uv-ruleset-{ruleset_id}.json")
        found = problems(responses)
        self.assertEqual(len(found), 4)
        self.assertTrue(all("lacks Restrict creations" in p for p in found))
        self.assertIn("'tags-are-immutable' includes refs/tags/v* but lacks Restrict creations", found[0])
        self.assertIn("'tag-requires-release' includes refs/tags/v*", found[1])
        self.assertIn("lacks Restrict updates", found[1])
        self.assertIn("'tags-are-immutable' includes refs/tags/go/v*", found[2])

    def test_a_recorded_environment_with_a_team_reviewer_and_any_tag_falls_short(self) -> None:
        responses = documented_responses()
        responses[f"/repos/{REPO}/environments/pypi"] = recorded("pip-environment-PyPI.json")
        responses[policies_path("pypi")] = recorded("pip-environment-PyPI-policies.json")
        self.assertEqual(
            problems(responses),
            [
                "the environment pypi requires review by Team pip-committers, not by raiderrobert alone",
                "the environment pypi deploys from tag *, not from tags matching v* alone",
            ],
        )

    def test_the_documented_settings_pass(self) -> None:
        self.assertEqual(problems(documented_responses()), [])

    def test_one_ruleset_for_each_namespace_passes(self) -> None:
        responses = documented_responses()
        first, second = documented_ruleset(1), documented_ruleset(2)
        first["conditions"]["ref_name"]["include"] = ["refs/tags/v*"]
        second["conditions"]["ref_name"]["include"] = ["refs/tags/go/v*"]
        responses[rulesets_path()] = [summary(first), summary(second)]
        responses[f"/repos/{REPO}/rulesets/1"] = first
        responses[f"/repos/{REPO}/rulesets/2"] = second
        self.assertEqual(problems(responses), [])

    def test_a_ruleset_that_covers_only_tags_like_a_release_falls_short(self) -> None:
        responses = documented_responses()
        ruleset = responses[f"/repos/{REPO}/rulesets/1"]
        assert isinstance(ruleset, dict)
        ruleset["conditions"]["ref_name"]["include"] = ["refs/tags/v0.2.0", "refs/tags/go/v[0-9]*"]
        self.assertEqual(
            problems(responses)[:2],
            ["no active tag ruleset includes refs/tags/v*", "no active tag ruleset includes refs/tags/go/v*"],
        )

    def test_an_exclusion_a_missing_rule_or_an_inactive_ruleset_falls_short(self) -> None:
        responses = documented_responses()
        ruleset = responses[f"/repos/{REPO}/rulesets/1"]
        assert isinstance(ruleset, dict)
        ruleset["conditions"]["ref_name"]["exclude"] = ["refs/tags/v9*"]
        ruleset["rules"] = [r for r in ruleset["rules"] if r["type"] != "non_fast_forward"]
        found = problems(responses)
        self.assertEqual(len(found), 2)
        self.assertIn("excludes refs/tags/v9*; lacks Block force pushes", found[0])
        listed = responses[rulesets_path()]
        assert isinstance(listed, list)
        listed[0]["enforcement"] = "evaluate"
        self.assertEqual(problems(responses)[0], "no active tag ruleset includes refs/tags/v*")

    def test_a_visible_bypass_list_must_be_the_admin_role_alone(self) -> None:
        responses = documented_responses()
        ruleset = responses[f"/repos/{REPO}/rulesets/1"]
        assert isinstance(ruleset, dict)
        ruleset["bypass_actors"] = [{"actor_id": 5, "actor_type": "RepositoryRole", "bypass_mode": "always"}]
        self.assertEqual(problems(responses), [])
        ruleset["bypass_actors"].append({"actor_id": 15368, "actor_type": "Integration", "bypass_mode": "always"})
        self.assertIn("other than the Repository admin role", problems(responses)[0])
        ruleset["bypass_actors"] = [{"actor_id": 4, "actor_type": "RepositoryRole", "bypass_mode": "always"}]
        self.assertIn("other than the Repository admin role", problems(responses)[0])

    def test_a_ruleset_the_workflow_itself_can_bypass_falls_short(self) -> None:
        responses = documented_responses()
        ruleset = responses[f"/repos/{REPO}/rulesets/1"]
        assert isinstance(ruleset, dict)
        for status in ("always", "pull_requests_only", "exempt"):
            ruleset["current_user_can_bypass"] = status
            self.assertIn("lets the workflow's own identity bypass it", problems(responses)[0])

    def test_a_ruleset_that_hides_both_its_bypass_list_and_the_workflows_status_falls_short(self) -> None:
        responses = documented_responses()
        ruleset = responses[f"/repos/{REPO}/rulesets/1"]
        assert isinstance(ruleset, dict)
        expected = "hides its bypass list and does not report whether the workflow's own identity can bypass it"
        for hidden in ({"current_user_can_bypass": None}, {}):
            ruleset.pop("current_user_can_bypass", None)
            ruleset.pop("bypass_actors", None)
            ruleset.update(hidden)
            found = problems(responses)
            self.assertEqual(len(found), 2)
            self.assertTrue(all(expected in p for p in found), found)
        self.assertNotIn("current_user_can_bypass", recorded("uv-ruleset-14390475.json"))

    def test_every_page_of_rulesets_is_read(self) -> None:
        responses = documented_responses()
        ruleset = responses[f"/repos/{REPO}/rulesets/1"]
        assert isinstance(ruleset, dict)
        disabled = [dict(summary(ruleset), id=1000 + i, enforcement="disabled") for i in range(100)]
        responses[rulesets_path(1)] = disabled
        responses[rulesets_path(2)] = [summary(ruleset)]
        api = FakeApi(responses)
        self.assertEqual(protection.problems(api, REPO, "raiderrobert"), [])
        self.assertIn(rulesets_path(2), api.asked)

    def test_an_unreadable_ruleset_list_stops_the_check(self) -> None:
        responses = documented_responses()
        del responses[rulesets_path()]
        with self.assertRaises(protection.Unreadable):
            problems(responses)

    def test_another_reviewer_or_an_administrator_bypass_falls_short(self) -> None:
        responses = documented_responses()
        environment = responses[f"/repos/{REPO}/environments/npm"]
        assert isinstance(environment, dict)
        reviewers = next(r for r in environment["protection_rules"] if r["type"] == "required_reviewers")
        reviewers["reviewers"].append({"type": "User", "reviewer": {"login": "someone-else"}})
        environment["can_admins_bypass"] = True
        self.assertEqual(
            problems(responses),
            [
                "the environment npm requires review by User raiderrobert, User someone-else, "
                "not by raiderrobert alone",
                "the environment npm lets administrators bypass its protection rules",
            ],
        )
        environment["protection_rules"] = [r for r in environment["protection_rules"] if r is not reviewers]
        del environment["can_admins_bypass"]
        self.assertEqual(
            problems(responses),
            [
                "the environment npm requires review by nobody, not by raiderrobert alone",
                "the environment npm lets administrators bypass its protection rules",
            ],
        )

    def test_any_deployment_source_besides_tags_matching_v_falls_short(self) -> None:
        for policies, shown in [
            ([{"name": "v*", "type": "tag"}, {"name": "main", "type": "branch"}], "tag v*, branch main"),
            ([{"name": "*", "type": "tag"}], "tag *"),
            ([{"name": "v*", "type": "tag"}, {"name": "x*", "type": "tag"}], "tag v*, tag x*"),
            ([], "none"),
        ]:
            responses = documented_responses()
            responses[policies_path("pypi")] = {"total_count": len(policies), "branch_policies": policies}
            self.assertEqual(
                problems(responses), [f"the environment pypi deploys from {shown}, not from tags matching v* alone"]
            )
        responses = documented_responses()
        environment = responses[f"/repos/{REPO}/environments/pypi"]
        assert isinstance(environment, dict)
        environment["deployment_branch_policy"] = {"protected_branches": True, "custom_branch_policies": False}
        self.assertEqual(problems(responses), ["the environment pypi does not limit deployments to selected tags"])

    def test_deployment_policies_are_read_to_their_stated_total(self) -> None:
        responses = documented_responses()
        responses[policies_path("pypi", 1)] = {"total_count": 2, "branch_policies": [{"name": "v*", "type": "tag"}]}
        responses[policies_path("pypi", 2)] = {"total_count": 2, "branch_policies": [{"name": "x*", "type": "tag"}]}
        self.assertEqual(
            problems(responses), ["the environment pypi deploys from tag v*, tag x*, not from tags matching v* alone"]
        )
        responses[policies_path("pypi", 2)] = {"total_count": 2, "branch_policies": []}
        with self.assertRaises(protection.Unreadable):
            problems(responses)


WHEELS = [
    "amino_lang-0.2.0-cp310-abi3-manylinux_2_28_x86_64.whl",
    "amino_lang-0.2.0-cp310-abi3-manylinux_2_28_aarch64.whl",
    "amino_lang-0.2.0-cp310-abi3-macosx_10_12_universal2.macosx_10_12_x86_64.macosx_11_0_arm64.whl",
    "amino_lang-0.2.0-cp310-abi3-win_amd64.whl",
    "amino_lang-0.2.0-cp310-abi3-win_arm64.whl",
    "amino_lang-0.2.0.tar.gz",
]


class PypiFilesTests(unittest.TestCase):
    def setUp(self) -> None:
        self.tmp = tempfile.TemporaryDirectory()
        self.dist = Path(self.tmp.name)
        self.digests = {}
        for name in WHEELS:
            (self.dist / name).write_bytes(name.encode())
            self.digests[name] = hashlib.sha256(name.encode()).hexdigest()

    def tearDown(self) -> None:
        self.tmp.cleanup()

    def never_sleep(self, seconds: float) -> None:
        raise AssertionError("the check waited when it should have failed or passed at once")

    def test_attestations_written_by_the_upload_are_not_distributions(self) -> None:
        for name in WHEELS:
            (self.dist / f"{name}.publish.attestation").write_text("{}")
        local = pypi.local_files(self.dist)
        self.assertEqual(local, self.digests)
        ok, lines = pypi.check(local, lambda: dict(self.digests), after=True, wait=600, sleep=self.never_sleep)
        self.assertTrue(ok, lines)
        self.assertEqual(len(lines), 6)

    def test_any_other_file_beside_the_distributions_is_an_error(self) -> None:
        (self.dist / "notes.txt").write_text("stray")
        with self.assertRaises(ValueError):
            pypi.local_files(self.dist)

    def test_a_file_with_other_bytes_fails_at_once_in_either_phase(self) -> None:
        remote = dict(self.digests, **{WHEELS[0]: "0" * 64})
        for after in (False, True):
            ok, lines = pypi.check(self.digests, lambda: remote, after=after, wait=600, sleep=self.never_sleep)
            self.assertFalse(ok)
            self.assertIn(f"PyPI's {WHEELS[0]} has SHA-256 {'0' * 64}", lines[0])

    def test_a_file_the_run_did_not_build_fails_at_once(self) -> None:
        remote = dict(self.digests, **{"amino_lang-0.2.0-py3-none-any.whl": "1" * 64})
        ok, lines = pypi.check(self.digests, lambda: remote, after=True, wait=600, sleep=self.never_sleep)
        self.assertFalse(ok)
        self.assertEqual(lines, ["PyPI has amino_lang-0.2.0-py3-none-any.whl, which this run did not build"])

    def test_before_the_upload_files_already_there_with_the_same_bytes_are_fine(self) -> None:
        remote = {name: self.digests[name] for name in WHEELS[:2]}
        ok, lines = pypi.check(self.digests, lambda: remote, after=False, wait=600, sleep=self.never_sleep)
        self.assertTrue(ok)
        self.assertEqual(sum("already on PyPI" in line for line in lines), 2)
        self.assertEqual(sum("to upload" in line for line in lines), 4)

    def test_after_the_upload_it_waits_for_files_the_api_does_not_list_yet(self) -> None:
        answers = [{n: self.digests[n] for n in WHEELS[:5]}, dict(self.digests)]
        slept: list[float] = []
        ok, _ = pypi.check(self.digests, lambda: answers.pop(0), after=True, wait=600, sleep=slept.append)
        self.assertTrue(ok)
        self.assertEqual(slept, [15])

    def test_after_the_upload_it_gives_up_when_a_file_never_appears(self) -> None:
        now = [0.0]
        ok, lines = pypi.check(
            self.digests,
            lambda: {n: self.digests[n] for n in WHEELS[:5]},
            after=True,
            wait=60,
            sleep=lambda s: now.__setitem__(0, now[0] + s),
            clock=lambda: now[0],
        )
        self.assertFalse(ok)
        self.assertEqual(lines, [f"PyPI does not list {WHEELS[5]} after 60 seconds"])


if __name__ == "__main__":
    unittest.main()
