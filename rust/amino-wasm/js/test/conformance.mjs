/**
 * Runs spec/conformance through one entry point of the WebAssembly wrapper, prints the pass count per file, and
 * writes each case's result as JSON lines, in the format amino-core's conformance test writes. The validator entry
 * point runs the schema and parse cases only.
 *
 * The wrapper cannot register custom operators or functions yet, so files that need them are skipped. Records are
 * passed as JavaScript values, as an application would, with integers outside the safe range read as `bigint`, so
 * their exact values reach the core through the wrapper's serializer. A case with only a UTF-8 form of its text does
 * not apply.
 *
 * Usage: node test/conformance.mjs index|browser|validator [results.jsonl]
 */
import { readFileSync, readdirSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const entry = process.argv[2] ?? "index";
const pkg = { index: "full", browser: "browser", validator: "validator" }[entry];
const { AminoError, Engine, init } = await import(`../dist/${entry}.js`);

const here = dirname(fileURLToPath(import.meta.url));
const corpus = join(here, "..", "..", "..", "..", "spec", "conformance");
await init(readFileSync(join(here, "..", "pkg", pkg, "amino_wasm_bg.wasm")));

function expand(expr) {
  const [macro, count, ...rest] = expr.split(":");
  const text = rest.join(":");
  const n = Number(count);
  switch (macro) {
    case "@deep":
      return "(".repeat(n) + (rest.length ? text : "score > 1") + ")".repeat(n);
    case "@open":
      return "(".repeat(n) + text;
    case "@long":
      return rest.length ? "score > 1" + " ".repeat(n - 9 - text.length) + text : "score > 1" + " ".repeat(n - 9);
    default:
      return expr;
  }
}

const exact = (key, value, context) =>
  typeof value === "number" && !Number.isSafeInteger(value) && /^-?[0-9]+$/.test(context.source)
    ? BigInt(context.source)
    : value;

function errorResult(e) {
  if (!(e instanceof AminoError)) throw e;
  return { ok: false, code: e.code, message: e.message, offset: e.offset };
}

function needsRegistration(doc) {
  return (doc.operators && typeof doc.operators === "object" && !Array.isArray(doc.operators)) || doc.functions;
}

const outcomes = [];
const skipped = [];
for (const kind of entry === "validator" ? ["schema", "parse"] : ["schema", "parse", "eval"]) {
  for (const name of readdirSync(join(corpus, kind)).filter((f) => f.endsWith(".json")).sort()) {
    const file = `${kind}/${name}`;
    const doc = JSON.parse(readFileSync(join(corpus, kind, name), "utf8"), kind === "eval" ? exact : undefined);
    if (needsRegistration(doc)) {
      skipped.push(file);
      continue;
    }
    const engine = kind === "schema" ? null : new Engine(doc.schema, { operators: doc.operators ?? "standard" });
    if (kind === "eval") {
      for (const t of doc.record_text ?? []) {
        doc.records.find((r) => Number(r.id) === t.id)[t.field] = String.fromCharCode(...t.utf16);
      }
    }
    for (const c of doc.cases) {
      let result;
      let pass;
      if (kind === "schema") {
        try {
          new Engine(c.schema).free();
          result = { ok: true };
        } catch (e) {
          result = errorResult(e);
        }
        pass = c.expect === "accept" ? result.ok : !result.ok && result.code === c.error;
        outcomes.push({ file, case: c.name, result, pass });
      } else if (kind === "parse") {
        let text;
        if (c.expression !== undefined) text = expand(c.expression);
        else if (c.expression_text.utf16) text = String.fromCharCode(...c.expression_text.utf16);
        else continue;
        const v = engine.validate(text);
        result = v.ok ? { ok: true, type: v.type } : { ok: false, code: v.code, message: v.message, offset: v.offset };
        pass = c.expect === "accept" ? result.ok && result.type === c.type : !result.ok && result.code === c.error;
        outcomes.push({ file, case: c.name, result, pass });
      } else {
        const ids = doc.records.map((r) => Number(r.id));
        try {
          const rule = engine.compile(c.expression);
          rule.filter(doc.records);
          const got = rule.outcomes(doc.records).map((o) => (o.kind === "value" ? (o.value === true ? "true" : "false") : o.kind));
          const pick = (o) => ids.filter((_, i) => got[i] === o).sort((a, b) => a - b);
          result = { ok: true, matches: pick("true"), unknown: pick("unknown"), error: pick("error") };
        } catch (e) {
          result = errorResult(e);
        }
        if (c.reject) {
          pass = !result.ok && result.code === c.reject;
        } else {
          const want = (k) => JSON.stringify([...(c[k] ?? [])].sort((a, b) => a - b));
          pass =
            result.ok &&
            want("matches") === JSON.stringify(result.matches) &&
            want("unknown") === JSON.stringify(result.unknown) &&
            want("error") === JSON.stringify(result.error);
        }
        outcomes.push({ file, case: c.expression, result, pass });
      }
    }
  }
}

const files = [...new Set(outcomes.map((o) => o.file))];
let passed = 0;
for (const f of files) {
  const cases = outcomes.filter((o) => o.file === f);
  const p = cases.filter((o) => o.pass).length;
  passed += p;
  console.log(`${f.padEnd(32)} ${String(p).padStart(3)}/${cases.length}`);
}
console.log(`${"total".padEnd(32)} ${String(passed).padStart(3)}/${outcomes.length}`);
for (const f of skipped) console.log(`skipped ${f}: needs custom operator or function registration`);
for (const o of outcomes.filter((o) => !o.pass)) console.log(`FAIL ${o.file} :: ${o.case} -> ${JSON.stringify(o.result)}`);
if (process.argv[3]) {
  writeFileSync(process.argv[3], outcomes.map(({ file, case: c, result }) => JSON.stringify({ file, case: c, result })).join("\n") + "\n");
}
process.exitCode = passed === outcomes.length ? 0 : 1;
