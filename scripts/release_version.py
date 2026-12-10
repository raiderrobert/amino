"""Prints the version the next release publishes, after checking that every package agrees on it.

The Python package (python/pyproject.toml, its entry in python/uv.lock, and the fallback in python/amino/__init__.py),
the npm package (typescript/package.json), and the newest section of each CHANGELOG (python/, typescript/, go/) must
name the same version. With ``--tag vX.Y.Z``, the tag must name it too. Exits with status 1 and a message on
standard error when anything disagrees.

Usage: python3 -I scripts/release_version.py [--tag vX.Y.Z]
"""

import argparse
import json
import re
import sys
import tomllib
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SEMVER = re.compile(r"\d+\.\d+\.\d+")


def changelog_version(path: Path) -> str | None:
    """The version that the first second-level heading of a CHANGELOG starts with, or None."""
    for line in path.read_text(encoding="utf-8").splitlines():
        if line.startswith("## "):
            match = SEMVER.match(line[3:])
            return match.group(0) if match else None
    return None


def locked_version(path: Path) -> str | None:
    """The version uv.lock records for the project itself, amino-lang, or None."""
    lock = tomllib.loads(path.read_text(encoding="utf-8"))
    for package in lock.get("package", []):
        if package.get("name") == "amino-lang" and package.get("source", {}).get("editable") == ".":
            return package.get("version")
    return None


def versions() -> dict[str, str | None]:
    """Each place that states the version, and the version it states."""
    pyproject = tomllib.loads((ROOT / "python/pyproject.toml").read_text(encoding="utf-8"))
    package = json.loads((ROOT / "typescript/package.json").read_text(encoding="utf-8"))
    fallback = re.search(r'__version__ = "([^"]+)"', (ROOT / "python/amino/__init__.py").read_text(encoding="utf-8"))
    return {
        "python/pyproject.toml": pyproject["project"]["version"],
        "python/uv.lock": locked_version(ROOT / "python/uv.lock"),
        "python/amino/__init__.py": fallback.group(1) if fallback else None,
        "typescript/package.json": package["version"],
        "python/CHANGELOG.md": changelog_version(ROOT / "python/CHANGELOG.md"),
        "typescript/CHANGELOG.md": changelog_version(ROOT / "typescript/CHANGELOG.md"),
        "go/CHANGELOG.md": changelog_version(ROOT / "go/CHANGELOG.md"),
    }


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--tag", help="the release tag, which must be v followed by the version")
    args = parser.parse_args()
    found = versions()
    distinct = set(found.values())
    if len(distinct) != 1 or None in distinct:
        for where, version in found.items():
            print(f"{where}: {version}", file=sys.stderr)
        print("the packages do not state one version", file=sys.stderr)
        return 1
    version = distinct.pop()
    assert version is not None
    if not SEMVER.fullmatch(version):
        print(f"{version} is not a version of the form X.Y.Z", file=sys.stderr)
        return 1
    if args.tag is not None and args.tag != f"v{version}":
        print(f"the tag {args.tag} does not name the version {version}", file=sys.stderr)
        return 1
    print(version)
    return 0


if __name__ == "__main__":
    sys.exit(main())
