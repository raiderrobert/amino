/**
 * Runs spec/conformance through one WebAssembly build of the npm package, prints the pass count per file, and writes
 * each case's result as JSON lines, in the format amino-core's conformance test writes. The validator build runs the
 * schema and parse cases only. Custom operators are registered without an implementation, and functions and custom
 * types with the corpus test functions and validators, as amino-core's test does.
 *
 * Records are passed as JavaScript values, as an application would, with integers outside the safe range read as
 * `bigint`, so their exact values reach the core through the package's serializer. A case with only a UTF-8 form of
 * its text does not apply.
 *
 * Usage: node conformance_wasm.mjs index|browser|validator [results.jsonl]
 */
import { readFileSync, readdirSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import { load } from "./wasm.mjs";

const entry = process.argv[2] ?? "index";
const { engine: build, AminoError, evaluates } = await load(entry);
const corpus = join(dirname(fileURLToPath(import.meta.url)), "..", "..", "spec", "conformance");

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

const TEST_FUNCTIONS = {
  fail: () => {
    throw new Error("corpus test function fail");
  },
  is_null: (x) => x === null || x === undefined,
  is_negative_zero: (x) => Object.is(x, -0),
  negative_zero: () => -0,
};

const TEST_VALIDATORS = { accept: () => true, true_only: (v) => v === true };

function options(doc) {
  const ops = doc.operators ?? "standard";
  const functions = Object.fromEntries(Object.entries(doc.functions ?? {}).map(([n, impl]) => [n, TEST_FUNCTIONS[impl]]));
  const types = (doc.types ?? []).map((t) => ({ name: t.name, base: t.base, validator: TEST_VALIDATORS[t.validator] }));
  if (typeof ops === "string" || Array.isArray(ops)) return { operators: ops, functions, types };
  const customOperators = ops.custom.map((d) => ({
    symbol: d.token,
    kind: d.fixity,
    bindingPower: d.binding_power,
    ...(d.associativity === undefined ? {} : { associativity: d.associativity }),
    inputTypes: d.input_types,
    returnType: d.result_type,
  }));
  return { operators: ops.preset, customOperators, functions, types };
}

function errorResult(e) {
  if (!(e instanceof AminoError)) throw e;
  return { ok: false, code: e.code, message: e.detail, offset: e.offset };
}

const outcomes = [];
for (const kind of evaluates ? ["schema", "parse", "eval"] : ["schema", "parse"]) {
  for (const name of readdirSync(join(corpus, kind)).filter((f) => f.endsWith(".json")).sort()) {
    const file = `${kind}/${name}`;
    const doc = JSON.parse(readFileSync(join(corpus, kind, name), "utf8"), kind === "eval" ? exact : undefined);
    const engine = kind === "schema" ? null : build(doc.schema, options(doc));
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
          build(c.schema).free();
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

/** SPEC.md §5.10: the export of each accepted schema loads, with the file's custom types, and exports to the same text. */
const exportProblems = [];
if (evaluates) {
  for (const kind of ["schema", "parse", "eval"]) {
    for (const name of readdirSync(join(corpus, kind)).filter((f) => f.endsWith(".json")).sort()) {
      const doc = JSON.parse(readFileSync(join(corpus, kind, name), "utf8"));
      const schemas = kind === "schema" ? doc.cases.map((c) => c.schema) : [doc.schema];
      const types = kind === "schema" ? {} : { types: options(doc).types };
      for (const schema of schemas) {
        let exported;
        try {
          exported = build(schema, types).export();
        } catch {
          continue;
        }
        try {
          const again = build(exported, types).export();
          if (again !== exported) exportProblems.push(`${kind}/${name}: ${JSON.stringify(exported)} became ${JSON.stringify(again)}`);
        } catch (e) {
          exportProblems.push(`${kind}/${name}: the export does not load: ${e}`);
        }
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
for (const p of exportProblems) console.log(`FAIL export: ${p}`);
if (evaluates) console.log(`${"export round trips".padEnd(32)} ${exportProblems.length === 0 ? "ok" : `${exportProblems.length} failed`}`);
process.exitCode = passed === outcomes.length && exportProblems.length === 0 ? 0 : 1;
