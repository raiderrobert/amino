#!/usr/bin/env bash
# Installs a packed tarball of the package into a fresh project, then loads each entry point in Node, type-checks old
# code against its declarations, and bundles it for browsers with esbuild and Vite.
#
# Usage: consumer/run.sh path/to/raiderrobert-amino-<version>.tgz
set -euo pipefail
tarball=$(cd "$(dirname "$1")" && pwd)/$(basename "$1")
here=$(cd "$(dirname "$0")" && pwd)
work=$(mktemp -d)
cp "$here"/checks.mjs "$here"/smoke.mjs "$here"/app.mjs "$here"/bundle.mjs "$here"/types.ts "$here"/tsconfig.json "$work"/
cd "$work"
printf '{"name": "amino-consumer", "private": true, "type": "module"}\n' > package.json
npm install --no-audit --no-fund --loglevel=error "$tarball" esbuild@0.25.12 vite@5.4.21 typescript@5.9.3
node smoke.mjs
npx tsc -p tsconfig.json
echo "the old API type-checks against the packed declarations"
node bundle.mjs
