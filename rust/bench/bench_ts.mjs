/**
 * Measures the npm package on the corpus inputs: validate-as-you-type (every prefix of every corpus expression, as a
 * user typing it), whole-expression validation, the length and depth limit cases, engine construction, and
 * evaluation of the eval corpus cases that every implementation measured in the run can compile, each evaluation
 * timed after a warm-up of its own. Measures the public API of each entry point
 * (the default `full` build, `browser`, and `validator`, which only validates), and the thin layer over the `full`
 * build for records loaded once.
 *
 * With `--baseline <dir>`, also measures the pure TypeScript package from before it moved onto WebAssembly, bundled
 * with esbuild from `<dir>/src/index.ts`, such as a checkout of `typescript/` from an older commit.
 *
 * Merges the results into results/ts.json, replacing earlier results with the same names.
 *
 * Usage: node bench_ts.mjs [--baseline <dir>]   (after `just build-wasm`)
 */
import { execFileSync } from "node:child_process";
import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import { load as loadWasm } from "./wasm.mjs";

const here = dirname(fileURLToPath(import.meta.url));
const root = join(here, "..", "..");
const corpus = join(root, "spec", "conformance");
const dist = join(root, "typescript", "dist");
const baselineAt = process.argv.indexOf("--baseline");

const pkg = {
  full: await import(join(dist, "full-node.js")),
  browser: await import(join(dist, "browser-node.js")),
  validator: await import(join(dist, "validator-node.js")),
};
const core = await loadWasm("index");

const publicApi = (entry) => ({
  engine: (schema) => entry.loadSchema(schema),
  validate: (e, text) => e.validate(text),
  compile: (e, text) => e.compile([{ id: "q", expr: text }]),
  filter: (rule, records) => rule.eval(records).map((r) => r.matched.length === 1),
});

const impls = {
  amino: publicApi(pkg.full),
  "amino/browser": publicApi(pkg.browser),
  "amino/validator": { engine: (schema) => pkg.validator.loadSchema(schema), validate: (e, text) => e.validate(text) },
  "core-full": {
    engine: (schema) => core.engine(schema),
    validate: (e, text) => e.validate(text),
    compile: (e, text) => e.compile(text),
    filter: (rule, records) => rule.filter(records),
  },
};

if (baselineAt > 0) {
  const dir = process.argv[baselineAt + 1];
  mkdirSync(join(here, ".build"), { recursive: true });
  const bundle = join(here, ".build", "pure-ts.mjs");
  execFileSync(join(root, "typescript", "node_modules", ".bin", "esbuild"), [
    join(dir, "src", "index.ts"),
    "--bundle",
    "--format=esm",
    "--platform=neutral",
    `--outfile=${bundle}`,
    "--log-level=warning",
  ]);
  const host = await import(bundle);
  impls["pure-ts"] = {
    engine: (schema) => new host.Engine(schema),
    validate: (e, text) => e.validate(text),
    compile: (e, text) => e.compile([{ id: "q", expr: text }]),
    filter: (rule, records) => rule.eval(records).map((r) => r.matched.length === 1),
  };
}

const read = (p) => JSON.parse(readFileSync(join(corpus, p), "utf8"));
const parseDoc = read("parse/standard.json");
const evalDocs = ["eval/basic.json", "eval/missing.json", "eval/strings.json", "eval/validation.json"].map(read);
const typed = [
  { schema: parseDoc.schema, exprs: parseDoc.cases.map((c) => c.expression).filter((e) => !e.startsWith("@")) },
  { schema: evalDocs[0].schema, exprs: evalDocs[0].cases.map((c) => c.expression) },
];

function timeLoop(fn, minMs = 300) {
  let iters = 0;
  const start = performance.now();
  let now = start;
  while (now - start < minMs) {
    fn();
    iters++;
    now = performance.now();
  }
  return (now - start) / iters;
}

function percentile(sorted, p) {
  return sorted[Math.min(sorted.length - 1, Math.floor(p * sorted.length))];
}

function compiles(impl, doc, c) {
  if (c.reject) return false;
  try {
    impl.compile(impl.engine(doc.schema), c.expression);
    return true;
  } catch {
    return false;
  }
}

const evaluating = Object.values(impls).filter((impl) => impl.compile);
const shared = evalDocs.map((doc) => doc.cases.filter((c) => evaluating.every((impl) => compiles(impl, doc, c))));

function warmed(fn, minMs) {
  for (let w = 0; w < 50; w++) fn();
  return timeLoop(fn, minMs);
}

const path = join(here, "results", "ts.json");
const results = existsSync(path) ? JSON.parse(readFileSync(path, "utf8")) : { implementations: {} };
results.node = process.version;
for (const [name, impl] of Object.entries(impls)) {
  const engines = typed.map((t) => impl.engine(t.schema));
  const prefixes = typed.flatMap((t, i) => t.exprs.flatMap((e) => [...e].map((_, k) => [i, [...e].slice(0, k + 1).join("")])));
  const sweep = () => {
    for (const [i, p] of prefixes) impl.validate(engines[i], p);
  };
  for (let w = 0; w < 20; w++) sweep();
  const sweepMs = timeLoop(sweep, 1000);
  const single = [];
  for (let r = 0; r < 5; r++) {
    for (const [i, p] of prefixes) {
      const s = process.hrtime.bigint();
      impl.validate(engines[i], p);
      single.push(Number(process.hrtime.bigint() - s) / 1000);
    }
  }
  single.sort((a, b) => a - b);
  const whole = typed.flatMap((t, i) => t.exprs.map((e) => [i, e]));
  const wholeMs = timeLoop(() => {
    for (const [i, e] of whole) impl.validate(engines[i], e);
  });
  const long = "score > 1" + " ".repeat(10000 - 9);
  const deep = "(".repeat(100) + "score > 1" + ")".repeat(100);
  const summary = {
    keystrokes: prefixes.length,
    keystrokeMeanUs: (sweepMs * 1000) / prefixes.length,
    keystrokeP50Us: percentile(single, 0.5),
    keystrokeP99Us: percentile(single, 0.99),
    keystrokeMaxUs: single[single.length - 1],
    wholeExpressionMeanUs: (wholeMs * 1000) / whole.length,
    long10000Us: timeLoop(() => impl.validate(engines[0], long)) * 1000,
    deep100Us: timeLoop(() => impl.validate(engines[0], deep)) * 1000,
    engineConstructUs: timeLoop(() => impl.engine(parseDoc.schema)) * 1000,
  };
  if (!impl.compile) {
    results.implementations[name] = summary;
    continue;
  }
  let evalPairs = 0;
  const rules = [];
  evalDocs.forEach((doc, i) => {
    const e = impl.engine(doc.schema);
    for (const c of shared[i]) {
      rules.push([impl.compile(e, c.expression), doc.records]);
      evalPairs += doc.records.length;
    }
  });
  const evalMs = warmed(() => {
    for (const [rule, records] of rules) impl.filter(rule, records);
  });
  const big = Array.from({ length: 100 }, () => evalDocs[0].records).flat();
  const bigRule = impl.compile(impl.engine(evalDocs[0].schema), "score > 40 and active = true or name contains 'ob'");
  const extra = {};
  if (name === "core-full") {
    const bigEngine = impl.engine(evalDocs[0].schema);
    const loadedRule = impl.compile(bigEngine, "score > 40 and active = true or name contains 'ob'");
    const loaded = bigEngine.load(big);
    extra.eval1200LoadedMs = warmed(() => loadedRule.filter(loaded));
    extra.load1200Ms = warmed(() => bigEngine.load(big).free());
  }
  results.implementations[name] = {
    ...summary,
    evalCorpusExpressions: rules.length,
    evalCorpusPairs: evalPairs,
    evalCorpusUsPerRecordExpression: (evalMs * 1000) / evalPairs,
    eval1200RecordsMs: warmed(() => impl.filter(bigRule, big)),
    ...extra,
  };
}

mkdirSync(join(here, "results"), { recursive: true });
writeFileSync(path, JSON.stringify(results, null, 2) + "\n");
console.log(JSON.stringify(results, null, 2));
