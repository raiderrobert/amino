/**
 * Runs the generated differential inputs through one entry point of the WebAssembly wrapper and writes JSON lines.
 *
 * Usage: node diff_wasm.mjs index|browser cases.json out.jsonl
 */
import { readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const [entry, casesPath, outPath] = process.argv.slice(2);
const pkg = { index: "full", browser: "browser" }[entry];
const { AminoError, Engine, init } = await import(`../amino-wasm/js/dist/${entry}.js`);

const here = dirname(fileURLToPath(import.meta.url));
await init(readFileSync(join(here, "..", "amino-wasm", "js", "pkg", pkg, "amino_wasm_bg.wasm")));
const doc = JSON.parse(readFileSync(casesPath, "utf8"));
const engine = new Engine(doc.schema);
const loaded = engine.load(doc.records);
const lines = [];
doc.expressions.forEach((text, i) => {
  const v = engine.validate(text);
  const result = v.ok ? { ok: true, type: v.type } : { ok: false, code: v.code, message: v.message, offset: v.offset };
  lines.push(JSON.stringify({ file: "validate", case: i, result }));
});
doc.eval_expressions.forEach((text, i) => {
  let result;
  try {
    const rule = engine.compile(text);
    const flags = rule.filter(doc.records);
    const loadedFlags = rule.filter(loaded);
    const ids = (f) => doc.records.filter((_, k) => f[k]).map((r) => r.id);
    result = { ok: true, matches: ids(flags), matchesLoaded: ids(loadedFlags) };
  } catch (e) {
    if (!(e instanceof AminoError)) throw e;
    result = { ok: false, code: e.code, message: e.message, offset: e.offset };
  }
  lines.push(JSON.stringify({ file: "filter", case: i, result }));
});
writeFileSync(outPath, lines.join("\n") + "\n");
