# Releasing

One tag, `vX.Y.Z`, releases the Python, npm, and Go packages together at one version, since all three run the same Rust core. [`.github/workflows/release.yml`](../.github/workflows/release.yml) builds and publishes them. It holds no tokens: PyPI and npm accept its uploads through trusted publishing, which checks the OpenID Connect identity GitHub gives the job.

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

1. In a pull request, set the new version in `python/pyproject.toml`, the fallback `__version__` in `python/amino/__init__.py`, `typescript/package.json`, and the newest heading of `python/CHANGELOG.md`, `typescript/CHANGELOG.md`, and `go/CHANGELOG.md`, such as `## 0.3.0: what changed`. Run `uv lock` in `python/` so that `python/uv.lock` has the new version too.
2. The Release workflow runs on every pull request. `scripts/release_version.py` checks that all of those places state one version. The workflow builds every wheel and the source distribution and tests them, packs and tests the npm package, and runs `npm publish --dry-run`. It also rebuilds the Go module's embedded WebAssembly module and tests the module. It publishes nothing.
3. After the pull request merges, tag the merge commit on `main` and push the tag:

   ```bash
   git tag -s v0.3.0 -m v0.3.0 origin/main
   git push origin v0.3.0
   ```

4. The workflow then checks that the tag names the version and is on `main`, and builds and tests everything again from the tag. If both environments allow the run, it then:
   - publishes to PyPI and npm
   - pushes `go/v0.3.0` at the same commit and asks the Go module proxy for it
   - creates the GitHub release

If a publishing job fails, rerun it from the workflow run. The other jobs' uploads stand. The PyPI job skips files PyPI already has, so a rerun finishes an upload that stopped partway.

## One-time setup

Only the owner of the accounts can do these. Do them before pushing the first tag.

1. **GitHub environments.** In the repository's settings, under Environments, create `pypi` and `npm`. For each, limit deployments to tags matching `v*`, and optionally add yourself as a required reviewer, so that each release waits for your approval before it publishes.
2. **PyPI.** At <https://pypi.org/manage/account/publishing/>, add a pending trusted publisher:
   - PyPI project name: `amino-lang`
   - owner: `raiderrobert`
   - repository: `amino`
   - workflow: `release.yml`
   - environment: `pypi`

   The first release creates the project.
3. **npm.** npm only lets you set a trusted publisher on a package that already exists, so publish a placeholder by hand first, from an account with two-factor authentication:

   ```bash
   mkdir amino-placeholder && cd amino-placeholder
   printf '{"name": "@raiderrobert/amino", "version": "0.0.0", "description": "Placeholder; see https://github.com/raiderrobert/amino", "license": "MIT"}\n' > package.json
   npm publish --access public
   ```

   Then, on the package's settings page on npmjs.com, add a trusted publisher for GitHub Actions:
   - user: `raiderrobert`
   - repository: `amino`
   - workflow: `release.yml`
   - environment: `npm`

   npm drops a trusted publisher that has not published within two days, so add it shortly before tagging. After the first release, set publishing access to "Require two-factor authentication and disallow tokens", and deprecate the placeholder with `npm deprecate @raiderrobert/amino@0.0.0 "placeholder"`.
4. **Tags.** If a ruleset protects tags, let GitHub Actions create tags matching `go/v*`, since the workflow pushes that tag with its own token.

The Go module needs no account. pkg.go.dev lists the version once the proxy has fetched it.
