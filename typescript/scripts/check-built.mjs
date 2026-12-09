/**
 * Runs before `pnpm pack`: the package is only usable with its WebAssembly modules and compiled JavaScript, which are
 * built, not committed. Build them first with `just build-wasm` in ../rust.
 */
import { existsSync } from "node:fs";

const needed = [
  "dist/full-node.js",
  "dist/full-web.js",
  "dist/browser-node.js",
  "dist/browser-web.js",
  "dist/validator-node.js",
  "dist/validator-web.js",
  "wasm/full/amino_full.js",
  "wasm/full/amino_full_bg.wasm",
  "wasm/browser/amino_browser.js",
  "wasm/browser/amino_browser_bg.wasm",
  "wasm/validator/amino_validator.js",
  "wasm/validator/amino_validator_bg.wasm",
];
const missing = needed.filter((f) => !existsSync(new URL(`../${f}`, import.meta.url)));
if (missing.length > 0) {
  console.error(`the package is not built; missing ${missing.join(", ")}`);
  console.error("build it first: cd ../rust && just build-wasm");
  process.exit(1);
}
