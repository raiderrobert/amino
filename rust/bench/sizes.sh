#!/usr/bin/env bash
# Measures each WebAssembly build of the npm package, and each entry point bundled and minified with esbuild: the
# package's JavaScript and the generated glue, without the .wasm file. Needs `just build-wasm` first.
set -euo pipefail
cd "$(dirname "$0")"
ts=../../typescript
esbuild=$ts/node_modules/.bin/esbuild
out=.build/sizes
mkdir -p "$out" results
measure() {
  printf '{"raw": %d, "gzip": %d, "brotli": %d}' "$(wc -c < "$1")" "$(gzip -9c "$1" | wc -c)" "$(brotli -q 11 -c "$1" | wc -c)"
}
bundle() {
  "$esbuild" "$1" --bundle --minify --format=esm --target=es2022 --outfile="$2" --log-level=warning
}
bundle "$ts/dist/full-web.js" "$out/full.min.js"
bundle "$ts/dist/browser-web.js" "$out/browser.min.js"
bundle "$ts/dist/validator-web.js" "$out/validator.min.js"
{
  printf '{\n'
  printf '  "wasm_full": %s,\n' "$(measure "$ts/wasm/full/amino_full_bg.wasm")"
  printf '  "wasm_full_js": %s,\n' "$(measure "$out/full.min.js")"
  printf '  "wasm_browser": %s,\n' "$(measure "$ts/wasm/browser/amino_browser_bg.wasm")"
  printf '  "wasm_browser_js": %s,\n' "$(measure "$out/browser.min.js")"
  printf '  "wasm_validator": %s,\n' "$(measure "$ts/wasm/validator/amino_validator_bg.wasm")"
  printf '  "wasm_validator_js": %s\n' "$(measure "$out/validator.min.js")"
  printf '}\n'
} > results/sizes.json
cat results/sizes.json
