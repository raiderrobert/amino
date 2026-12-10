"""Checks that the repository settings docs/releasing.md requires for a release are in place, through GitHub's REST API.

A release publishes whatever the `vX.Y.Z` tag points at, so the authority to create that tag, and the approval of
each publishing job, must live in repository settings rather than in the workflow, which runs from the tagged
commit. This checks the settings docs/releasing.md gives, exactly:

- For each release namespace, `refs/tags/v*` and `refs/tags/go/v*`, an active tag ruleset includes it by that
  pattern, or includes all tags, excludes nothing, and has the rules Restrict creations, Restrict updates, Restrict
  deletions, and Block force pushes. When the API shows the ruleset's bypass list, which it does only to people who
  can edit the ruleset, it must be the Repository admin role alone, always allowed. When it does not, the API must
  report that the caller can never bypass the ruleset, and the owner checks the list by hand; a ruleset that shows
  neither is a problem.
- The `pypi` and `npm` environments each require exactly one reviewer, the release authority, do not let
  administrators bypass that, and deploy from exactly one source: tags matching `v*`.

Reads every page of each list and treats a list that ends short of its stated total as a problem. Prints each
problem. With ``--enforce``, exits with status 1 when there is one, or when the API cannot be read; without it,
prints them as warnings and exits with status 0, for pull requests, which run before the settings exist.

Usage: python3 -I scripts/check_release_protection.py --repo OWNER/NAME --reviewer LOGIN [--enforce]
"""

import argparse
import json
import os
import sys
import urllib.error
import urllib.request
from collections.abc import Callable

API = os.environ.get("GITHUB_API_URL", "https://api.github.com")
ENVIRONMENTS = ("pypi", "npm")
NAMESPACES = ("refs/tags/v*", "refs/tags/go/v*")
TAG_RULES = {
    "creation": "Restrict creations",
    "update": "Restrict updates",
    "deletion": "Restrict deletions",
    "non_fast_forward": "Block force pushes",
}
REPOSITORY_ADMIN = {"actor_type": "RepositoryRole", "actor_id": 5, "bypass_mode": "always"}
PAGE = 100

Get = Callable[[str], object]


class Unreadable(Exception):
    """The API returned something the check cannot judge, so it cannot vouch for the settings."""


def get(path: str) -> object:
    """The JSON at an API path, or None when it does not exist."""
    request = urllib.request.Request(f"{API}{path}", headers={"Accept": "application/vnd.github+json"})
    token = os.environ.get("GH_TOKEN") or os.environ.get("GITHUB_TOKEN")
    if token:
        request.add_header("Authorization", f"Bearer {token}")
    try:
        with urllib.request.urlopen(request, timeout=30) as response:
            return json.load(response)
    except urllib.error.HTTPError as e:
        if e.code == 404:
            return None
        raise Unreadable(f"GET {path} failed with HTTP {e.code}") from e


def tag_rulesets(api: Get, repo: str) -> list[dict]:
    """Every active tag ruleset that applies to the repository, with its conditions and rules."""
    listed: list = []
    page = 1
    while True:
        batch = api(f"/repos/{repo}/rulesets?targets=tag&includes_parents=true&per_page={PAGE}&page={page}")
        if not isinstance(batch, list):
            raise Unreadable(f"the list of {repo}'s rulesets, page {page}, is not a list")
        listed += batch
        if len(batch) < PAGE:
            break
        page += 1
    rulesets = []
    for summary in listed:
        if summary.get("target") != "tag" or summary.get("enforcement") != "active":
            continue
        detail = api(f"/repos/{repo}/rulesets/{summary['id']}")
        if not isinstance(detail, dict):
            raise Unreadable(f"the ruleset {summary['id']} of {repo} cannot be read")
        rulesets.append(detail)
    return rulesets


def ruleset_shortfalls(ruleset: dict, namespace: str) -> list[str] | None:
    """What a ruleset lacks to protect a namespace as documented, or None when it does not include the namespace."""
    names = ruleset.get("conditions", {}).get("ref_name", {})
    if namespace not in names.get("include", []) and "~ALL" not in names.get("include", []):
        return None
    out = []
    if names.get("exclude"):
        out.append(f"excludes {', '.join(names['exclude'])}")
    present = {rule.get("type") for rule in ruleset.get("rules", [])}
    out += [f"lacks {label}" for rule, label in TAG_RULES.items() if rule not in present]
    actors = ruleset.get("bypass_actors")
    if isinstance(actors, list):
        listed = [{k: a.get(k) for k in REPOSITORY_ADMIN} for a in actors]
        if listed != [REPOSITORY_ADMIN]:
            out.append("lets someone other than the Repository admin role, always allowed, bypass it")
    elif ruleset.get("current_user_can_bypass") is None:
        out.append("hides its bypass list and does not report whether the workflow's own identity can bypass it")
    elif ruleset.get("current_user_can_bypass") != "never":
        out.append("lets the workflow's own identity bypass it")
    return out


def ruleset_problems(api: Get, repo: str) -> list[str]:
    """What the active tag rulesets leave unprotected in each release namespace."""
    rulesets = tag_rulesets(api, repo)
    problems = []
    for namespace in NAMESPACES:
        found = [(r, ruleset_shortfalls(r, namespace)) for r in rulesets]
        covering = [(r, s) for r, s in found if s is not None]
        if any(not s for _, s in covering):
            continue
        if not covering:
            problems.append(f"no active tag ruleset includes {namespace}")
        for ruleset, shortfalls in covering:
            assert shortfalls is not None
            problems.append(f"the tag ruleset {ruleset.get('name')!r} includes {namespace} but {'; '.join(shortfalls)}")
    return problems


def deployment_policies(api: Get, repo: str, name: str) -> list[dict]:
    """Every deployment policy of an environment, read page by page up to the total the API states."""
    policies: list = []
    page = 1
    while True:
        batch = api(f"/repos/{repo}/environments/{name}/deployment-branch-policies?per_page={PAGE}&page={page}")
        if not isinstance(batch, dict) or not isinstance(batch.get("total_count"), int):
            raise Unreadable(f"the deployment policies of the environment {name}, page {page}, cannot be read")
        found = batch.get("branch_policies", [])
        policies += found
        if len(policies) >= batch["total_count"]:
            return policies
        if not found:
            raise Unreadable(
                f"the environment {name} states {batch['total_count']} deployment policies, and has {len(policies)}"
            )
        page += 1


def environment_problems(api: Get, repo: str, name: str, reviewer: str) -> list[str]:
    """What the environment lacks to stand as the release authority's approval of each release."""
    environment = api(f"/repos/{repo}/environments/{name}")
    if not isinstance(environment, dict):
        return [f"the environment {name} does not exist"]
    problems = []
    rules = environment.get("protection_rules", [])
    reviewers = [
        (r.get("type"), (r.get("reviewer") or {}).get("login") or (r.get("reviewer") or {}).get("slug"))
        for rule in rules
        if rule.get("type") == "required_reviewers"
        for r in rule.get("reviewers", [])
    ]
    if reviewers != [("User", reviewer)]:
        shown = ", ".join(f"{kind} {who}" for kind, who in reviewers) or "nobody"
        problems.append(f"the environment {name} requires review by {shown}, not by {reviewer} alone")
    if environment.get("can_admins_bypass") is not False:
        problems.append(f"the environment {name} lets administrators bypass its protection rules")
    branch_policy = environment.get("deployment_branch_policy")
    if branch_policy != {"protected_branches": False, "custom_branch_policies": True}:
        problems.append(f"the environment {name} does not limit deployments to selected tags")
        return problems
    policies = [(p.get("type"), p.get("name")) for p in deployment_policies(api, repo, name)]
    if policies != [("tag", "v*")]:
        shown = ", ".join(f"{kind} {pattern}" for kind, pattern in policies) or "none"
        problems.append(f"the environment {name} deploys from {shown}, not from tags matching v* alone")
    return problems


def problems(api: Get, repo: str, reviewer: str) -> list[str]:
    """Every way the repository's settings fall short of docs/releasing.md."""
    found = ruleset_problems(api, repo)
    for name in ENVIRONMENTS:
        found += environment_problems(api, repo, name, reviewer)
    return found


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--repo", required=True, help="the repository, OWNER/NAME")
    parser.add_argument("--reviewer", required=True, help="the login of the release authority")
    parser.add_argument("--enforce", action="store_true", help="exit with status 1 when a protection is missing")
    args = parser.parse_args()
    level = "error" if args.enforce else "warning"
    try:
        found = problems(get, args.repo, args.reviewer)
    except (Unreadable, urllib.error.URLError, json.JSONDecodeError, KeyError) as e:
        print(f"::{level}::the repository settings cannot be checked: {e}")
        return 1 if args.enforce else 0
    for problem in found:
        print(f"::{level}::{problem}")
    if not found:
        print("The release tag ruleset and the publishing environments are as docs/releasing.md requires.")
        print("Check the ruleset's bypass list by hand unless the API showed it.")
    return 1 if found and args.enforce else 0


if __name__ == "__main__":
    sys.exit(main())
