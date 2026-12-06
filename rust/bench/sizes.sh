#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")"
js=../amino-wasm/js
esbuild=$js/node_modules/.bin/esbuild
out=.build/sizes
mkdir -p "$out" results
measure() {
  printf '{"raw": %d, "gzip": %d, "brotli": %d}' "$(wc -c < "$1")" "$(gzip -9c "$1" | wc -c)" "$(brotli -q 11 -c "$1" | wc -c)"
}
bundle() {
  "$esbuild" "$1" --bundle --minify --format=esm --target=es2022 --outfile="$2" --log-level=warning
}
bundle ../../typescript/src/index.ts "$out/ts-host.min.js"
bundle "$js/dist/index.js" "$out/wrapper-full.min.js"
bundle "$js/dist/browser.js" "$out/wrapper-browser.min.js"
bundle "$js/dist/validator.js" "$out/wrapper-validator.min.js"
{
  printf '{\n'
  printf '  "ts_host_bundle": %s,\n' "$(measure "$out/ts-host.min.js")"
  printf '  "wasm_full": %s,\n' "$(measure "$js/pkg/full/amino_wasm_bg.wasm")"
  printf '  "wasm_full_js": %s,\n' "$(measure "$out/wrapper-full.min.js")"
  printf '  "wasm_browser": %s,\n' "$(measure "$js/pkg/browser/amino_wasm_bg.wasm")"
  printf '  "wasm_browser_js": %s,\n' "$(measure "$out/wrapper-browser.min.js")"
  printf '  "wasm_validator": %s,\n' "$(measure "$js/pkg/validator/amino_wasm_bg.wasm")"
  printf '  "wasm_validator_js": %s\n' "$(measure "$out/wrapper-validator.min.js")"
  printf '}\n'
} > results/sizes.json
cat results/sizes.json
