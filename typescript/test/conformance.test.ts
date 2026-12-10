/**
 * Runs ../spec/conformance through every entry point. Cases whose xfail map has a "typescript" entry are expected
 * failures here; other hosts' entries are ignored and the case must pass. The evaluating entry points check each
 * eval case's unknown and error outcome lists as well as its matches (SPEC.md §9.7); the validator entry point runs
 * the schema and parse cases.
 */
import { readFileSync, readdirSync } from "node:fs";
import { join } from "node:path";
import { describe, expect, it } from "vitest";

import * as browser from "../src/browser-node.js";
import * as full from "../src/full-node.js";
import type { Code, OperatorDef, Options } from "../src/full-node.js";
import * as validator from "../src/validator-node.js";

type XFail = Partial<Record<string, string>>;

const CORPUS = join(__dirname, "..", "..", "spec", "conformance");

interface ParseCase {
  name: string;
  expression: string;
  expression_text?: { utf16?: number[]; utf8?: string };
  expect: "accept" | "reject";
  type?: string;
  error?: string;
  xfail?: XFail;
}
interface CustomOperator {
  token: string;
  fixity: "infix" | "prefix";
  binding_power: number;
  associativity?: "left" | "right" | "none";
  input_types: string[];
  result_type: string;
}
interface TypeRegistration {
  name: string;
  base: "Int" | "Float" | "Str" | "Bool";
  validator: "accept" | "true_only";
}
interface ParseFile {
  schema: string;
  types?: TypeRegistration[];
  operators?: "standard" | "minimal" | string[] | { preset: "standard" | "minimal" | string[]; custom: CustomOperator[] };
  cases: ParseCase[];
}
interface EvalCase {
  expression: string;
  matches?: number[];
  unknown?: number[];
  error?: number[];
  reject?: string;
  xfail?: XFail;
}
interface SchemaCase {
  name: string;
  schema: string;
  expect: "accept" | "reject";
  error?: string;
  xfail?: XFail;
}
interface EvalFile {
  schema: string;
  types?: TypeRegistration[];
  functions?: Record<string, "fail" | "is_null" | "is_negative_zero" | "negative_zero">;
  records: Record<string, unknown>[];
  record_text?: { id: number; field: string; utf16?: number[] }[];
  cases: EvalCase[];
}

/** The corpus test functions defined in spec/conformance/README.md. */
const TEST_FUNCTIONS = {
  fail: (): unknown => {
    throw new Error("corpus test function fail");
  },
  is_null: (x?: unknown): unknown => x === null || x === undefined,
  is_negative_zero: (x?: unknown): unknown => Object.is(x, -0),
  negative_zero: (): unknown => -0,
};

/** The corpus test validators defined in spec/conformance/README.md. */
const TEST_VALIDATORS = { accept: (): boolean => true, true_only: (v: unknown): boolean => v === true };

/** A file's custom types, registered with the corpus test validators. */
function typeOptions(types: TypeRegistration[] | undefined): Options {
  return types === undefined ? {} : { types: types.map((t) => ({ name: t.name, base: t.base, validator: TEST_VALIDATORS[t.validator] })) };
}

const placeholder = (): unknown => {
  throw new Error("parse cases never evaluate a custom operator");
};

function operatorOptions(spec: ParseFile["operators"]): Options {
  if (spec === undefined) return {};
  if (typeof spec === "string" || Array.isArray(spec)) return { operators: spec };
  const customOperators: OperatorDef[] = spec.custom.map((d) => ({
    ...(/^[A-Za-z_]/.test(d.token) ? { keyword: d.token } : { symbol: d.token }),
    kind: d.fixity,
    bindingPower: d.binding_power,
    ...(d.associativity === undefined ? {} : { associativity: d.associativity }),
    inputTypes: d.input_types,
    returnType: d.result_type,
    fn: placeholder,
  }));
  return { operators: spec.preset, customOperators };
}

function files(kind: string): string[] {
  const dir = join(CORPUS, kind);
  return readdirSync(dir)
    .filter((f) => f.endsWith(".json"))
    .sort()
    .map((f) => join(dir, f));
}

/**
 * Reads a corpus file. Integers outside the safe range become `bigint`, read from their source text, so records reach
 * the engine with their exact values, as an application that reads them exactly would pass them.
 */
function load<T>(path: string): T {
  const exact = (_key: string, value: unknown, context?: { source?: string }): unknown =>
    typeof value === "number" && !Number.isSafeInteger(value) && /^-?[0-9]+$/.test(context?.source ?? "")
      ? BigInt(context?.source as string)
      : value;
  return JSON.parse(readFileSync(path, "utf8"), exact as (key: string, value: unknown) => unknown) as T;
}

function expandMacro(expr: string): string {
  if (!expr.startsWith("@")) return expr;
  const [name, count, ...rest] = expr.slice(1).split(":");
  const n = Number(count);
  const text = rest.join(":");
  if (name === "deep") return "(".repeat(n) + (text || "score > 1") + ")".repeat(n);
  if (name === "open") return "(".repeat(n) + text;
  if (name === "long") {
    const head = "score > 1";
    const bytes = (s: string): number => new TextEncoder().encode(s).length;
    return head + " ".repeat(n - bytes(head) - bytes(text)) + text;
  }
  throw new Error(`unknown macro ${expr}`);
}

/** Runs a check; under an xfail for this host, a pass is an error and a failure is expected. */
function guarded(xfails: XFail | undefined, check: () => void): void {
  const reason = xfails?.["typescript"];
  if (reason === undefined) {
    check();
    return;
  }
  let failed = false;
  try {
    check();
  } catch {
    failed = true;
  }
  if (!failed) throw new Error(`marked xfail for typescript but passed; remove the marker: ${reason}`);
}

function codeOf(fn: () => unknown): Code | "none" {
  try {
    fn();
  } catch (e) {
    if (e instanceof full.AminoError || e instanceof validator.AminoError) return e.code;
    throw e;
  }
  return "none";
}

/**
 * The schema texts the parse and eval cases run against: each file's schema, and its export, which must denote the
 * same schema (SPEC.md §5.10, spec/conformance/README.md).
 */
const SOURCES = ["schema", "export"] as const;

function schemaFrom(source: (typeof SOURCES)[number], schema: string, types: TypeRegistration[] | undefined): string {
  return source === "schema" ? schema : full.loadSchema(schema, typeOptions(types)).exportSchema();
}

const entries = [
  ["full", full],
  ["browser", browser],
  ["validator", validator],
] as const;

for (const [name, entry] of entries) {
  describe(`${name}: parse`, () => {
    for (const [source, path] of SOURCES.flatMap((src) => files("parse").map((p) => [src, p] as const))) {
      const f = load<ParseFile>(path);
      const engine = entry.loadSchema(schemaFrom(source, f.schema, f.types), { ...operatorOptions(f.operators), ...typeOptions(f.types) });
      describe(`${source}: ${path.split("/").pop() as string}`, () => {
        for (const c of f.cases) {
          if (c.expression_text !== undefined && c.expression_text.utf16 === undefined) continue;
          const text =
            c.expression_text?.utf16 !== undefined ? String.fromCharCode(...c.expression_text.utf16) : expandMacro(c.expression);
          it(c.name, () => {
            guarded(c.xfail, () => {
              const result = engine.validate(text);
              if (c.expect === "accept") {
                if (!result.ok) throw new Error(`expected accept, got ${result.error.message}`);
                expect(result.type).toBe(c.type);
              } else {
                if (result.ok) throw new Error(`expected reject with ${c.error}, got accept`);
                expect(result.error.code).toBe(c.error);
              }
            });
          });
        }
      });
    }
  });

  describe(`${name}: schema`, () => {
    for (const path of files("schema")) {
      const f = load<{ cases: SchemaCase[] }>(path);
      describe(path.split("/").pop() as string, () => {
        for (const c of f.cases) {
          it(c.name, () => {
            guarded(c.xfail, () => {
              const code = codeOf(() => entry.loadSchema(c.schema));
              expect(code).toBe(c.expect === "accept" ? "none" : c.error);
            });
          });
        }
      });
    }
  });
}

for (const [name, entry] of [
  ["full", full],
  ["browser", browser],
] as const) {
  describe(`${name}: eval`, () => {
    for (const [source, path] of SOURCES.flatMap((src) => files("eval").map((p) => [src, p] as const))) {
      const f = load<EvalFile>(path);
      const functions = Object.fromEntries(Object.entries(f.functions ?? {}).map(([fn, impl]) => [fn, TEST_FUNCTIONS[impl]]));
      const records = f.records.map((r) => ({ ...r }));
      for (const rt of f.record_text ?? []) {
        const r = records.find((x) => x.id === rt.id);
        if (r !== undefined && rt.utf16 !== undefined) r[rt.field] = String.fromCharCode(...rt.utf16);
      }
      const engine = entry.loadSchema(schemaFrom(source, f.schema, f.types), { functions, ...typeOptions(f.types) });
      describe(`${source}: ${path.split("/").pop() as string}`, () => {
        for (const c of f.cases) {
          it(c.expression, () => {
            guarded(c.xfail, () => {
              if (c.reject !== undefined) {
                expect(codeOf(() => engine.compile([{ id: "q", expr: c.expression }]))).toBe(c.reject);
                return;
              }
              const compiled = engine.compile([{ id: "q", expr: c.expression }]);
              const ids = records.map((r) => r["id"] as number);
              const got = compiled
                .eval(records)
                .filter((r) => r.matched.length === 1)
                .map((r) => r.id as number)
                .sort((a, b) => a - b);
              expect(got).toEqual(c.matches);
              const outcomes = compiled.outcomes(records).map((o) => o["q"]);
              const kinds = (kind: string): number[] => ids.filter((_, i) => outcomes[i]?.kind === kind).sort((a, b) => a - b);
              expect(kinds("unknown")).toEqual(c.unknown ?? []);
              expect(kinds("error")).toEqual(c.error ?? []);
            });
          });
        }
      });
    }
  });
}

/** Every schema the corpus accepts, with the custom types its file registers. */
function acceptedSchemas(): [string, string, TypeRegistration[] | undefined][] {
  const out: [string, string, TypeRegistration[] | undefined][] = [];
  for (const path of files("schema")) {
    for (const c of load<{ cases: SchemaCase[] }>(path).cases) {
      if (c.expect === "accept") out.push([`${path.split("/").pop() as string}::${c.name}`, c.schema, undefined]);
    }
  }
  for (const kind of ["parse", "eval"]) {
    for (const path of files(kind)) {
      const f = load<ParseFile>(path);
      out.push([`${kind}/${path.split("/").pop() as string}`, f.schema, f.types]);
    }
  }
  return out;
}

describe("export (SPEC.md §5.10)", () => {
  for (const [label, text, types] of acceptedSchemas()) {
    it(`${label}: the export loads and exports to the same text`, () => {
      const exported = full.loadSchema(text, typeOptions(types)).exportSchema();
      expect(full.loadSchema(exported, typeOptions(types)).exportSchema()).toBe(exported);
      expect(full.loadSchema(exported, typeOptions(types)).schema.export()).toBe(exported);
    });
  }
});
