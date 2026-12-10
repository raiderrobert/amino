#!/usr/bin/env bash
# Measures the Go package: its speed on the corpus inputs (main.go), the first engine of a fresh process, and the
# size of the smallest program that evaluates with it (size/), stripped and not. Given the directory of another
# version of the package, such as `git archive <commit> go | tar -x -C /tmp/old` for the pure Go package from
# before it moved onto the core, measures that version too, under the label pure-go. Writes ../results/go.json.
#
# Usage: bench.sh [baseline-go-directory]
set -euo pipefail
cd "$(dirname "$0")"
here=$PWD
out=$(mktemp -d)
trap 'rm -rf "$out"' EXIT

measure() {
  local label=$1 module=$2 work="$out/$1"
  mkdir -p "$work"
  cp -R main.go size go.mod "$work/"
  (cd "$work" && go mod edit -replace "github.com/raiderrobert/amino/go=$module" && go mod tidy >/dev/null 2>&1 \
    && sed -i.bak "s#\"../../../spec/conformance\"#\"$here/../../../spec/conformance\"#" main.go \
    && go build -o bench . \
    && go build -trimpath -o size.bin ./size && go build -trimpath -ldflags='-s -w' -o size-stripped.bin ./size)
  "$work/bench" -label "$label" > "$work/speed.json"
  for _ in 1 2 3; do "$work/bench" -cold -label "$label"; done > "$work/cold.json"
  printf '{"%s": {"sizeProgramBytes": %d, "sizeProgramStrippedBytes": %d}}\n' "$label" \
    "$(wc -c < "$work/size.bin")" "$(wc -c < "$work/size-stripped.bin")" > "$work/size.json"
}

measure amino "$(cd ../../../go && pwd)"
if [ $# -gt 0 ]; then
  measure pure-go "$(cd "$1" && pwd)"
fi
wasm=../../../go/internal/core/amino.wasm
python3 - "$out" "$wasm" > ../results/go.json <<'PY'
import gzip, json, pathlib, sys
out, wasm = pathlib.Path(sys.argv[1]), pathlib.Path(sys.argv[2])
results = {"implementations": {}}
for label in sorted(p.name for p in out.iterdir()):
    r = results["implementations"].setdefault(label, {})
    speed = json.loads((out / label / "speed.json").read_text())
    results["go"] = speed.pop("go")
    r.update(speed[label])
    colds = [json.loads(line)[label]["firstEngineAndParseMs"] for line in (out / label / "cold.json").read_text().splitlines()]
    r["firstEngineAndParseMs"] = sorted(colds)[len(colds) // 2]
    r.update(json.loads((out / label / "size.json").read_text())[label])
data = wasm.read_bytes()
results["wasm"] = {"raw": len(data), "gzip": len(gzip.compress(data, 9))}
print(json.dumps(results, indent=2))
PY
cat ../results/go.json
