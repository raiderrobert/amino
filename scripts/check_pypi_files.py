"""Compares the files PyPI has for a release with the files this run built, by name and SHA-256.

Before the upload (``--before``), any file PyPI already has for the version must be one of the local files, with
the same bytes: a rerun after a partial upload may skip those, but a file built by another run fails the job. After
the upload (``--after``), PyPI must have exactly the local files, with the same bytes. PyPI's JSON API can lag behind
an upload, so ``--after`` waits for missing files, up to ``--wait`` seconds, but fails at once on a file whose bytes
differ or that the run did not build.

Usage: python3 -I scripts/check_pypi_files.py --project NAME --version X.Y.Z --dist DIR (--before | --after)
"""

import argparse
import hashlib
import json
import sys
import time
import urllib.error
import urllib.request
from pathlib import Path


def remote_files(project: str, version: str) -> dict[str, str]:
    """The SHA-256 of each file PyPI has for the version, by file name; empty when it has none."""
    url = f"https://pypi.org/pypi/{project}/{version}/json"
    request = urllib.request.Request(url, headers={"Accept": "application/json", "Cache-Control": "no-cache"})
    try:
        with urllib.request.urlopen(request, timeout=30) as response:
            release = json.load(response)
    except urllib.error.HTTPError as e:
        if e.code == 404:
            return {}
        raise
    return {f["filename"]: f["digests"]["sha256"] for f in release.get("urls", [])}


def local_files(dist: Path) -> dict[str, str]:
    """The SHA-256 of each file in the directory, by file name."""
    return {p.name: hashlib.sha256(p.read_bytes()).hexdigest() for p in sorted(dist.iterdir()) if p.is_file()}


def conflicts(local: dict[str, str], remote: dict[str, str]) -> list[str]:
    """The files PyPI has that differ from, or are not among, the local files."""
    out = []
    for name, digest in sorted(remote.items()):
        if name not in local:
            out.append(f"PyPI has {name}, which this run did not build")
        elif digest != local[name]:
            out.append(f"PyPI's {name} has SHA-256 {digest}, and this run's has {local[name]}")
    return out


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--project", required=True)
    parser.add_argument("--version", required=True)
    parser.add_argument("--dist", required=True, type=Path)
    phase = parser.add_mutually_exclusive_group(required=True)
    phase.add_argument("--before", action="store_true")
    phase.add_argument("--after", action="store_true")
    parser.add_argument("--wait", type=int, default=600, help="seconds --after waits for missing files")
    args = parser.parse_args()
    local = local_files(args.dist)
    if not local:
        print(f"{args.dist} has no files", file=sys.stderr)
        return 1
    deadline = time.monotonic() + args.wait
    while True:
        remote = remote_files(args.project, args.version)
        problems = conflicts(local, remote)
        if problems:
            for problem in problems:
                print(problem, file=sys.stderr)
            return 1
        missing = sorted(set(local) - set(remote))
        if args.before:
            for name in sorted(local):
                print(f"{name}: {'already on PyPI with the same bytes' if name in remote else 'to upload'}")
            return 0
        if not missing:
            for name, digest in sorted(local.items()):
                print(f"{name}: on PyPI with SHA-256 {digest}")
            return 0
        if time.monotonic() >= deadline:
            print(f"PyPI does not list {', '.join(missing)} after {args.wait} seconds", file=sys.stderr)
            return 1
        time.sleep(15)


if __name__ == "__main__":
    sys.exit(main())
