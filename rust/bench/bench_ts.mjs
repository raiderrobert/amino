/**
 * Compares the WebAssembly wrapper with the current TypeScript host on the same corpus inputs.
 *
 * Measures validate-as-you-type (every prefix of every corpus expression, as a user typing it), whole-expression
 * validation, the length and depth limit cases, engine construction, and evaluation of the eval corpus cases that
 * every implementation can compile.
 * Writes results/ts.json.
 *
 * Usage: node bench_ts.mjs   (after `just build-wasm`; bundles the TypeScript host with esbuild)
 */
import { execFileSync } from "node:child_process";
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const root = join(here, "..", "..");
const corpus = join(root, "spec", "conformance");
const jsDir = join(here, "..", "amino-wasm", "js");
mkdirSync(join(here, ".build"), { recursive: true });
const hostBundle = join(here, ".build", "ts-host.mjs");
execFileSync(join(jsDir, "node_modules", ".bin", "esbuild"), [
  join(root, "typescript", "src", "index.ts"),
  "--bundle",
  "--format=esm",
  "--platform=neutral",
  `--outfile=${hostBundle}`,
  "--log-level=warning",
]);

const host = await import(hostBundle);
const builds = {};
const wasmInitMs = {};
for (const [entry, pkg] of [["index", "full"], ["browser", "browser"], ["validator", "validator"]]) {
  builds[entry] = await import(join(jsDir, "dist", `${entry}.js`));
  const bytes = readFileSync(join(jsDir, "pkg", pkg, "amino_wasm_bg.wasm"));
  const t0 = performance.now();
  await builds[entry].init(bytes);
  wasmInitMs[pkg] = performance.now() - t0;
}
const wasm = builds.index;

const load = (p) => JSON.parse(readFileSync(join(corpus, p), "utf8"));
const parseDoc = load("parse/standard.json");
const evalDocs = ["eval/basic.json", "eval/missing.json", "eval/strings.json", "eval/validation.json"].map(load);
for (const doc of evalDocs) {
  doc.cases = doc.cases.filter((c) => {
    if (c.reject) return false;
    try {
      new host.Engine(doc.schema).compile([{ id: "q", expr: c.expression }]);
      return true;
    } catch {
      return false;
    }
  });
}
const typed = [
  { schema: parseDoc.schema, exprs: parseDoc.cases.map((c) => c.expression).filter((e) => !e.startsWith("@")) },
  { schema: evalDocs[0].schema, exprs: evalDocs[0].cases.map((c) => c.expression) },
];

const impls = {
  "ts-host": {
    engine: (schema) => new host.Engine(schema),
    validate: (e, text) => e.validate(text),
    compile: (e, text) => e.compile([{ id: "q", expr: text }]),
    filter: (rule, records) => rule.eval(records).map((r) => r.matched.length === 1),
  },
  "rust-wasm": {
    engine: (schema) => new wasm.Engine(schema),
    validate: (e, text) => e.validate(text),
    compile: (e, text) => e.compile(text),
    filter: (rule, records) => rule.filter(records),
  },
  "rust-wasm-browser": {
    engine: (schema) => new builds.browser.Engine(schema),
    validate: (e, text) => e.validate(text),
    compile: (e, text) => e.compile(text),
    filter: (rule, records) => rule.filter(records),
  },
  "rust-wasm-validator": {
    engine: (schema) => new builds.validator.Engine(schema),
    validate: (e, text) => e.validate(text),
  },
};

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

const results = { node: process.version, wasmInitMs, implementations: {} };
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
  const longUs = timeLoop(() => impl.validate(engines[0], long)) * 1000;
  const deepUs = timeLoop(() => impl.validate(engines[0], deep)) * 1000;
  const constructUs = timeLoop(() => impl.engine(parseDoc.schema)) * 1000;

  const summary = {
    keystrokes: prefixes.length,
    keystrokeMeanUs: (sweepMs * 1000) / prefixes.length,
    keystrokeP50Us: percentile(single, 0.5),
    keystrokeP99Us: percentile(single, 0.99),
    keystrokeMaxUs: single[single.length - 1],
    wholeExpressionMeanUs: (wholeMs * 1000) / whole.length,
    long10000Us: longUs,
    deep100Us: deepUs,
    engineConstructUs: constructUs,
  };
  if (!impl.compile) {
    results.implementations[name] = summary;
    continue;
  }
  let evalPairs = 0;
  const rules = [];
  for (const doc of evalDocs) {
    const e = impl.engine(doc.schema);
    for (const c of doc.cases) {
      rules.push([impl.compile(e, c.expression), doc.records]);
      evalPairs += doc.records.length;
    }
  }
  const evalMs = timeLoop(() => {
    for (const [rule, records] of rules) impl.filter(rule, records);
  });
  const big = Array.from({ length: 100 }, () => evalDocs[0].records).flat();
  const bigRule = impl.compile(impl.engine(evalDocs[0].schema), "score > 40 and active = true or name contains 'ob'");
  const bigMs = timeLoop(() => impl.filter(bigRule, big));

  const extra = {};
  if (name.startsWith("rust-wasm")) {
    const bigEngine = impl.engine(evalDocs[0].schema);
    const loadedRule = impl.compile(bigEngine, "score > 40 and active = true or name contains 'ob'");
    const loaded = bigEngine.load(big);
    extra.eval1200LoadedMs = timeLoop(() => loadedRule.filter(loaded));
    extra.load1200Ms = timeLoop(() => bigEngine.load(big));
    const patternEngine = impl.engine("id: Int\ncode: Str? {pattern: '[A-Z]{2}[0-9]+'}\nword: Str? {pattern: '\\p{Lu}\\p{Ll}*'}");
    const values = ["AB12", "ab12", "Zebra", "zebra", "\u00c9t\u00e9", "Q", "XY0000000"];
    const patternRecords = Array.from({ length: 1200 }, (_, i) => ({ id: i, code: values[i % 7], word: values[(i + 3) % 7] }));
    extra.patternLoad1200Ms = timeLoop(() => patternEngine.load(patternRecords));
  }
  results.implementations[name] = {
    ...summary,
    evalCorpusUsPerRecordExpression: (evalMs * 1000) / evalPairs,
    eval1200RecordsMs: bigMs,
    ...extra,
  };
}

mkdirSync(join(here, "results"), { recursive: true });
writeFileSync(join(here, "results", "ts.json"), JSON.stringify(results, null, 2) + "\n");
console.log(JSON.stringify(results, null, 2));
