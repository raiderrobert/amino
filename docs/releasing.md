# Releasing

One tag, `vX.Y.Z`, releases the Python, npm, and Go packages together at one version, since all three run the same Rust core. [`.github/workflows/release.yml`](../.github/workflows/release.yml) builds and publishes them. PyPI and npm accept its uploads through trusted publishing, which checks the OpenID Connect identity GitHub gives the job, so no publish token is stored anywhere. Creating the GitHub release uses the job's own short-lived GitHub token.

The workflow runs from the tagged commit, so it cannot be the authority on whether that commit should be released. Two repository settings are that authority: a tag ruleset that lets only the release authority, the repository's administrators, create release tags, and environments that hold each publishing job until an administrator approves it. The workflow refuses to publish when either is missing, but someone able to change the workflow could change that check too, so the settings are prerequisites, not hardening.

## What a release publishes

| Package | Where | Name |
|---|---|---|
| Python | PyPI | `amino-lang`, imported as `amino`; `amino` on PyPI is another project |
| npm | npmjs.com | `@raiderrobert/amino` |
| Go | the Git tag `go/vX.Y.Z`, which the Go module proxy serves | `github.com/raiderrobert/amino/go` |

The PyPI release has five abi3 wheels for Python 3.10 and later and a source distribution:

- Linux on x86_64 and aarch64, glibc 2.28 or newer
- macOS, one universal2 wheel for x86_64 and arm64
- Windows on x86_64 and arm64

A GitHub release for the tag carries the same wheels, source distribution, and npm tarball.

## Steps

1. In a pull request, set the new version in:
   - `python/pyproject.toml`
   - the fallback `__version__` in `python/amino/__init__.py`
   - `typescript/package.json`
   - the newest heading of `python/CHANGELOG.md`, `typescript/CHANGELOG.md`, and `go/CHANGELOG.md`, such as `## 0.3.0: what changed`

   Run `uv lock` in `python/` so that `python/uv.lock` records the new version too.
2. The Release workflow runs on every pull request and publishes nothing:
   - `scripts/release_version.py` checks that all of those places, `uv.lock` included, state one version.
   - It builds every wheel and the source distribution and tests them.
   - It packs and tests the npm package and runs `npm publish --dry-run`.
   - It rebuilds the Go module's embedded WebAssembly module and tests the module.
   - `scripts/check_release_protection.py` reports, as warnings, every way the repository settings below differ from what this page says.
3. After the pull request merges, find its merge commit and check that `main` is at it:

   ```bash
   git fetch origin main
   git log -1 --format='%H %s' origin/main   # the release pull request's merge commit
   ```

4. Tag that commit twice, the Go module's tag first, and push both tags together:

   ```bash
   commit=$(git rev-parse origin/main)       # the commit you just checked
   git tag -s go/v0.3.0 -m go/v0.3.0 "$commit"
   git tag -s v0.3.0 -m v0.3.0 "$commit"
   git push --atomic origin go/v0.3.0 v0.3.0
   ```

5. The `v0.3.0` tag starts the workflow:
   - It checks that the tag names the version, that its commit is on `main`, and that `go/v0.3.0` is at the same commit.
   - It checks that the tag ruleset and both environments are exactly as described below, and refuses to publish if anything differs or cannot be read.
   - It builds and tests everything again from the tag.
6. The PyPI and npm jobs then wait for approval in their environments. Before approving each one, open the run and check that its commit is the merge commit from step 3.
7. After approval:
   - Before uploading, the PyPI job checks that any file PyPI already has for the version is one of this run's, with the same SHA-256. After uploading, it checks that PyPI has exactly this run's six files, the five wheels and the source distribution. The attestations the upload writes beside them are metadata of those files on PyPI, not files of the release, so the check leaves them out.
   - The npm job publishes the tarball with provenance unless npm already has the version with the same integrity hash, and fails if npm has different bytes.
   - The workflow then asks the Go module proxy for the version and creates the GitHub release.

If a publishing job fails, rerun it from the workflow run. A rerun skips files the registry already has with the same bytes and fails on any whose bytes differ, so it can finish an upload that stopped partway but cannot publish two different builds under one version.

## One-time setup

Only the owner of the repository and of the registry accounts can do these. Do all of them before pushing the first tag.

1. **Tag ruleset.** In the repository's Settings, open Rules, then Rulesets, and choose New ruleset, then New tag ruleset:
   - Ruleset name: `Release tags`
   - Enforcement status: Active
   - Bypass list: Repository admin, set to Always allow, and nobody else
   - Target tags: Include by pattern `v*`, and Include by pattern `go/v*`
   - Rules:
     - Restrict creations
     - Restrict updates
     - Restrict deletions
     - Block force pushes

   Only administrators can then create, move, or delete a release tag. The workflow checks that an active tag ruleset includes `v*` and `go/v*`, or all tags, excludes nothing, and has all four rules. GitHub shows the bypass list only to people who can edit the ruleset, so the workflow requires GitHub to report that its own identity can never bypass the ruleset, and refuses to publish when GitHub reports neither the list nor that. Check the bypass list yourself after any change.
2. **Environments.** In Settings, open Environments and create `pypi` and `npm`, each with:
   - Required reviewers: `raiderrobert`. Leave "Prevent self-review" off while you are the only maintainer, since you approve your own releases.
   - Allow administrators to bypass configured protection rules: off
   - Deployment branches and tags: Selected branches and tags, with one rule, Tag, pattern `v*`, and no branch rule

   The workflow checks that `raiderrobert` is the only required reviewer, that administrators cannot bypass, and that the tag pattern `v*` is the only deployment rule, and refuses to publish otherwise.
3. **PyPI.** At <https://pypi.org/manage/account/publishing/>, add a pending trusted publisher:
   - PyPI project name: `amino-lang`
   - Owner: `raiderrobert`
   - Repository name: `amino`
   - Workflow name: `release.yml`
   - Environment name: `pypi`

   The first release creates the project. Afterwards, on the project's Publishing page, check that this is its only publisher.
4. **npm.** npm only lets you add a trusted publisher to a package that already exists, so publish a placeholder by hand first, from an account with two-factor authentication:

   ```bash
   mkdir amino-placeholder && cd amino-placeholder
   printf '{"name": "@raiderrobert/amino", "version": "0.0.0", "description": "Placeholder; see https://github.com/raiderrobert/amino", "license": "MIT"}\n' > package.json
   npm publish --access public
   ```

   Then, on the package's Settings page on npmjs.com, under Trusted Publisher, choose GitHub Actions:
   - Organization or user: `raiderrobert`
   - Repository: `amino`
   - Workflow filename: `release.yml`
   - Environment name: `npm`
   - Allowed actions: turn on **Allow npm publish**. A new trusted publisher only allows staging, and the workflow publishes directly. Leave dist-tag management off.

   npm drops a trusted publisher that has not published within two days, so add it shortly before tagging. After the first release:
   - Under Publishing access, choose "Require two-factor authentication and disallow tokens".
   - Deprecate the placeholder with `npm deprecate @raiderrobert/amino@0.0.0 "placeholder"`.
   - On the 0.2.0 version page, check that npm shows a provenance attestation from this repository's `release.yml`.

The Go module needs no account. pkg.go.dev lists the version once the proxy has fetched it.
