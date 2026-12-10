/**
 * Bundles app.mjs for browsers with esbuild and with Vite, then runs each bundle in Node with a `fetch` that reads
 * file URLs, which is what a browser does over HTTP: the checks pass only if every WebAssembly module the bundle refers
 * to is where the bundle looks for it.
 *
 * esbuild leaves `new URL("…_bg.wasm", import.meta.url)` alone, so its output needs the three modules copied beside
 * the bundle, as the README says. Vite copies them as assets itself; `base: "./"` makes their URLs relative to the
 * bundle, so this check can load it from disk.
 */
import { copyFileSync, readFileSync, readdirSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

import { build as esbuild } from "esbuild";
import { build as vite } from "vite";

const here = dirname(fileURLToPath(import.meta.url));

globalThis.fetch = async (input) => {
  const url = input instanceof Request ? input.url : String(input);
  if (!url.startsWith("file:")) throw new Error(`unexpected fetch of ${url}`);
  return new Response(readFileSync(fileURLToPath(url)), { headers: { "content-type": "application/wasm" } });
};

async function run(name, file) {
  globalThis.aminoChecked = false;
  await import(`${pathToFileURL(file).href}?${name}`);
  if (!globalThis.aminoChecked) throw new Error(`${name}: the bundle did not finish`);
  console.log(`${name}: the bundle loads every entry point and works`);
}

const esbuildOut = join(here, "out-esbuild");
await esbuild({
  entryPoints: [join(here, "app.mjs")],
  bundle: true,
  format: "esm",
  platform: "browser",
  target: "es2022",
  outfile: join(esbuildOut, "app.js"),
  logLevel: "warning",
});
const pkg = join(here, "node_modules", "@raiderrobert", "amino", "wasm");
for (const variant of ["full", "browser", "validator"]) {
  copyFileSync(join(pkg, variant, `amino_${variant}_bg.wasm`), join(esbuildOut, `amino_${variant}_bg.wasm`));
}
await run("esbuild", join(esbuildOut, "app.js"));

const viteOut = join(here, "out-vite");
await vite({
  root: here,
  logLevel: "warn",
  configFile: false,
  base: "./",
  build: {
    outDir: viteOut,
    emptyOutDir: true,
    target: "es2022",
    rollupOptions: { input: join(here, "app.mjs"), output: { entryFileNames: "app.js" } },
  },
});
const wasm = readdirSync(join(viteOut, "assets")).filter((f) => f.endsWith(".wasm"));
if (wasm.length !== 3) throw new Error(`vite: expected three WebAssembly assets, got ${wasm.join(", ")}`);
await run("vite", join(viteOut, "app.js"));
