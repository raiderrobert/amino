"""Checks that the repository settings a release depends on are in place, through GitHub's REST API.

A release publishes whatever the `vX.Y.Z` tag points at, so the authority to create that tag, and the approval of
each publishing job, must live in repository settings rather than in the workflow, which runs from the tagged
commit. This checks, for one release tag:

- Active tag rulesets cover both `refs/tags/vX.Y.Z` and `refs/tags/go/vX.Y.Z` and restrict creating, updating, and
  deleting them. Who may bypass the rulesets is visible only to people who can edit them, so it is not checked.
- The `pypi` and `npm` environments exist, require a reviewer, do not let administrators bypass that, and deploy only
  from tags their policies match, the release tag among them, and from no branch.

Prints each problem. With ``--enforce``, exits with status 1 when there is one; without it, prints the problems as
warnings and exits with status 0, for pull requests, which run before the settings exist.

Usage: python3 -I scripts/check_release_protection.py --repo OWNER/NAME --tag vX.Y.Z [--enforce]
"""

import argparse
import json
import os
import re
import sys
import urllib.error
import urllib.request

API = os.environ.get("GITHUB_API_URL", "https://api.github.com")
ENVIRONMENTS = ("pypi", "npm")
TAG_RULES = {"creation", "update", "deletion"}


def get(path: str) -> object | None:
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
        raise


def matches(pattern: str, ref: str) -> bool:
    """Whether a ruleset or deployment policy pattern matches a ref, `*` stopping at `/` and `**` not."""
    if pattern == "~ALL":
        return True
    parts = re.split(r"(\*\*|\*|\?)", pattern)
    regex = "".join({"**": ".*", "*": "[^/]*", "?": "[^/]"}.get(p, re.escape(p)) for p in parts)
    return re.fullmatch(regex, ref) is not None


def ruleset_problems(repo: str, tag: str) -> list[str]:
    """What the active tag rulesets leave unprotected for the release tag and its Go module tag."""
    listed = get(f"/repos/{repo}/rulesets?targets=tag&includes_parents=true&per_page=100") or []
    assert isinstance(listed, list)
    rulesets = []
    for summary in listed:
        if summary.get("target") != "tag" or summary.get("enforcement") != "active":
            continue
        detail = get(f"/repos/{repo}/rulesets/{summary['id']}")
        if isinstance(detail, dict):
            rulesets.append(detail)
    problems = []
    for ref in (f"refs/tags/{tag}", f"refs/tags/go/{tag}"):
        rules: set[str] = set()
        for ruleset in rulesets:
            names = ruleset.get("conditions", {}).get("ref_name", {})
            included = any(matches(p, ref) for p in names.get("include", []))
            excluded = any(matches(p, ref) for p in names.get("exclude", []))
            if included and not excluded:
                rules |= {rule["type"] for rule in ruleset.get("rules", [])}
        missing = sorted(TAG_RULES - rules)
        if missing:
            problems.append(f"no active tag ruleset restricts {', '.join(missing)} of {ref}")
    return problems


def environment_problems(repo: str, name: str, tag: str) -> list[str]:
    """What the environment lacks to stand as an independent approval of a release from the tag."""
    environment = get(f"/repos/{repo}/environments/{name}")
    if not isinstance(environment, dict):
        return [f"the environment {name} does not exist"]
    problems = []
    rules = environment.get("protection_rules", [])
    if not any(r.get("type") == "required_reviewers" and r.get("reviewers") for r in rules):
        problems.append(f"the environment {name} requires no reviewer")
    if environment.get("can_admins_bypass", True):
        problems.append(f"the environment {name} lets administrators bypass its protection rules")
    branch_policy = environment.get("deployment_branch_policy") or {}
    if not branch_policy.get("custom_branch_policies"):
        problems.append(f"the environment {name} does not limit deployments to selected tags")
        return problems
    listed = get(f"/repos/{repo}/environments/{name}/deployment-branch-policies?per_page=100") or {}
    assert isinstance(listed, dict)
    policies = listed.get("branch_policies", [])
    if any(p.get("type", "branch") != "tag" for p in policies):
        problems.append(f"the environment {name} allows deployments from branches")
    if not any(p.get("type") == "tag" and matches(p["name"], tag) for p in policies):
        problems.append(f"the environment {name} does not allow deployments from the tag {tag}")
    return problems


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--repo", required=True, help="the repository, OWNER/NAME")
    parser.add_argument("--tag", required=True, help="the release tag, vX.Y.Z")
    parser.add_argument("--enforce", action="store_true", help="exit with status 1 when a protection is missing")
    args = parser.parse_args()
    problems = ruleset_problems(args.repo, args.tag)
    for name in ENVIRONMENTS:
        problems += environment_problems(args.repo, name, args.tag)
    for problem in problems:
        print(f"::{'error' if args.enforce else 'warning'}::{problem}")
    if not problems:
        print(f"{args.tag}: the release tags and the publishing environments are protected")
    return 1 if problems and args.enforce else 0


if __name__ == "__main__":
    sys.exit(main())
