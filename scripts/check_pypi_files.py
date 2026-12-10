"""Compares the files PyPI has for a release with the distributions this run built, by name and SHA-256.

The distributions are the wheels and the source distribution in ``--dist``. The publishing action writes a
``.publish.attestation`` file beside each one; PyPI keeps attestations as metadata of their files, not as files of
the release, so they are left out, and any other file in the directory is an error.

Before the upload (``--before``), any file PyPI already has for the version must be one of the distributions, with
the same bytes: a rerun after a partial upload may skip those, but a file built by another run fails the job. After
the upload (``--after``), PyPI must have exactly the distributions, with the same bytes. PyPI's JSON API can lag
behind an upload, so ``--after`` waits for missing files, up to ``--wait`` seconds, but fails at once on a file whose
bytes differ or that the run did not build.

Usage: python3 -I scripts/check_pypi_files.py --project NAME --version X.Y.Z --dist DIR (--before | --after)
"""

import argparse
import hashlib
import json
import sys
import time
import urllib.error
import urllib.request
from collections.abc import Callable
from pathlib import Path

ATTESTATION = ".publish.attestation"
DISTRIBUTIONS = (".whl", ".tar.gz")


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
    """The SHA-256 of each distribution in the directory, by file name, leaving out attestations."""
    out = {}
    for path in sorted(dist.iterdir()):
        if path.name.endswith(ATTESTATION):
            continue
        if not path.is_file() or not path.name.endswith(DISTRIBUTIONS):
            raise ValueError(f"{path} is neither a distribution nor an attestation")
        out[path.name] = hashlib.sha256(path.read_bytes()).hexdigest()
    return out


def conflicts(local: dict[str, str], remote: dict[str, str]) -> list[str]:
    """The files PyPI has that differ from, or are not among, the local distributions."""
    out = []
    for name, digest in sorted(remote.items()):
        if name not in local:
            out.append(f"PyPI has {name}, which this run did not build")
        elif digest != local[name]:
            out.append(f"PyPI's {name} has SHA-256 {digest}, and this run's has {local[name]}")
    return out


def check(
    local: dict[str, str],
    fetch: Callable[[], dict[str, str]],
    after: bool,
    wait: float,
    sleep: Callable[[float], None] = time.sleep,
    clock: Callable[[], float] = time.monotonic,
) -> tuple[bool, list[str]]:
    """Whether PyPI's files agree with the local distributions for the phase, and what to report."""
    deadline = clock() + wait
    while True:
        remote = fetch()
        problems = conflicts(local, remote)
        if problems:
            return False, problems
        missing = sorted(set(local) - set(remote))
        if not after:
            return True, [
                f"{n}: {'already on PyPI with the same bytes' if n in remote else 'to upload'}" for n in local
            ]
        if not missing:
            return True, [f"{n}: on PyPI with SHA-256 {d}" for n, d in sorted(local.items())]
        if clock() >= deadline:
            return False, [f"PyPI does not list {', '.join(missing)} after {wait:g} seconds"]
        sleep(15)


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
        print(f"{args.dist} has no distributions", file=sys.stderr)
        return 1
    ok, lines = check(local, lambda: remote_files(args.project, args.version), args.after, args.wait)
    for line in lines:
        print(line, file=sys.stdout if ok else sys.stderr)
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
