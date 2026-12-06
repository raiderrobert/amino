/**
 * Runs spec/conformance through one entry point of the WebAssembly wrapper, prints the pass count per file, and
 * writes each case's outcome as JSON lines, in the format amino-core's conformance test writes. The validator entry
 * point runs the schema and parse cases only.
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
  if (expr.startsWith("@deep:")) {
    const n = Number(expr.slice(6));
    return "(".repeat(n) + "score > 1" + ")".repeat(n);
  }
  if (expr.startsWith("@long:")) {
    const n = Number(expr.slice(6));
    return "score > 1" + " ".repeat(n - 9);
  }
  return expr;
}

function errorResult(e) {
  if (!(e instanceof AminoError)) throw e;
  return { ok: false, code: e.code, message: e.message, offset: e.offset };
}

const outcomes = [];
for (const kind of entry === "validator" ? ["schema", "parse"] : ["schema", "parse", "eval"]) {
  for (const name of readdirSync(join(corpus, kind)).filter((f) => f.endsWith(".json")).sort()) {
    const file = `${kind}/${name}`;
    const doc = JSON.parse(readFileSync(join(corpus, kind, name), "utf8"));
    const engine = kind === "schema" ? null : new Engine(doc.schema, { operators: doc.operators ?? "standard" });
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
        const v = engine.validate(expand(c.expression));
        result = v.ok ? { ok: true, type: v.type } : { ok: false, code: v.code, message: v.message, offset: v.offset };
        pass = c.expect === "accept" ? result.ok && result.type === c.type : !result.ok && result.code === c.error;
        outcomes.push({ file, case: c.name, result, pass });
      } else {
        try {
          const rule = engine.compile(c.expression);
          const flags = rule.filter(doc.records);
          const matches = doc.records.filter((_, i) => flags[i]).map((r) => r.id).sort((a, b) => a - b);
          result = { ok: true, matches };
        } catch (e) {
          result = errorResult(e);
        }
        pass = result.ok && JSON.stringify(result.matches) === JSON.stringify(c.matches);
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
for (const o of outcomes.filter((o) => !o.pass)) console.log(`FAIL ${o.file} :: ${o.case} -> ${JSON.stringify(o.result)}`);
if (process.argv[3]) {
  writeFileSync(process.argv[3], outcomes.map(({ file, case: c, result }) => JSON.stringify({ file, case: c, result })).join("\n") + "\n");
}
process.exitCode = passed === outcomes.length ? 0 : 1;
