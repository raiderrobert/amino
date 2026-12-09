/**
 * Runs the generated differential inputs through one entry point of the WebAssembly wrapper and writes JSON lines:
 * every expression's validation, and for the evaluating builds every eval expression's matches, its outcomes for
 * each record, and the validation report for each loaded record. Integers outside the safe range are read as
 * `bigint`, so the records match what the other runs read.
 *
 * Usage: node diff_wasm.mjs index|browser|validator cases.json out.jsonl
 */
import { readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const [entry, casesPath, outPath] = process.argv.slice(2);
const pkg = { index: "full", browser: "browser", validator: "validator" }[entry];
const { AminoError, Engine, init } = await import(`../amino-wasm/js/dist/${entry}.js`);

const here = dirname(fileURLToPath(import.meta.url));
await init(readFileSync(join(here, "..", "amino-wasm", "js", "pkg", pkg, "amino_wasm_bg.wasm")));
const exact = (key, value, context) =>
  typeof value === "number" && !Number.isSafeInteger(value) && /^-?[0-9]+$/.test(context.source)
    ? BigInt(context.source)
    : value;
const doc = JSON.parse(readFileSync(casesPath, "utf8"), exact);
const engine = new Engine(doc.schema);
const lines = [];
const error = (e) => {
  if (!(e instanceof AminoError)) throw e;
  return { ok: false, code: e.code, message: e.message, offset: e.offset };
};
doc.expressions.forEach((text, i) => {
  const v = engine.validate(text);
  const result = v.ok ? { ok: true, type: v.type } : { ok: false, code: v.code, message: v.message, offset: v.offset };
  lines.push(JSON.stringify({ file: "validate", case: i, result }));
});

function canonical(value, type) {
  if (typeof value === "boolean") return `b:${value}`;
  if (typeof value === "string") return `s:${value}`;
  if (typeof value === "bigint") return `i:${value}`;
  if (type === "Float") {
    const view = new DataView(new ArrayBuffer(8));
    view.setFloat64(0, value);
    return `f:${view.getBigUint64(0).toString(16).padStart(16, "0")}`;
  }
  return `i:${value}`;
}

if (entry !== "validator") {
  const loaded = engine.load(doc.records);
  lines.push(JSON.stringify({ file: "reports", case: 0, result: loaded.reports() }));
  const ids = (f) => doc.records.filter((_, k) => f[k]).map((r) => Number(r.id));
  doc.eval_expressions.forEach((text, i) => {
    let rule;
    try {
      rule = engine.compile(text);
    } catch (e) {
      lines.push(JSON.stringify({ file: "filter", case: i, result: error(e) }));
      return;
    }
    let result;
    try {
      result = { ok: true, matches: ids(rule.filter(doc.records)), matchesLoaded: ids(rule.filter(loaded)) };
    } catch (e) {
      result = error(e);
    }
    lines.push(JSON.stringify({ file: "filter", case: i, result }));
    const outcomes = rule.outcomes(doc.records).map((o) => (o.kind === "value" ? canonical(o.value, rule.type) : o.kind));
    const loadedOutcomes = rule
      .outcomes(loaded)
      .map((o) => (o.kind === "value" ? canonical(o.value, rule.type) : o.kind));
    lines.push(JSON.stringify({ file: "outcomes", case: i, result: { outcomes, loadedOutcomes } }));
  });
}
writeFileSync(outPath, lines.join("\n") + "\n");
