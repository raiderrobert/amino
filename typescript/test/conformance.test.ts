/**
 * Runs ../spec/conformance against this implementation. Cases whose xfail map
 * has a "typescript" entry are expected failures here; other hosts' entries
 * are ignored and the case must pass.
 */
import { readFileSync, readdirSync } from "node:fs";
import { join } from "node:path";
import { describe, expect, it } from "vitest";

import { isAminoError, loadSchema, type Options } from "../src/index.js";
import type { OperatorDef } from "../src/operators.js";

type XFail = Partial<Record<"python" | "go" | "typescript", string>>;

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
interface ParseFile {
  schema: string;
  operators?: "standard" | "minimal" | string[] | { preset: "standard" | "minimal" | string[]; custom: CustomOperator[] };
  cases: ParseCase[];
}
interface EvalCase {
  expression: string;
  matches?: number[];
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
interface SchemaFile {
  cases: SchemaCase[];
}
interface EvalFile {
  schema: string;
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

/**
 * Turns a parse file's operators field into engine options. Custom operators
 * get no implementation, since parse cases never evaluate them, and "none"
 * associativity is passed as "left" because this host has no
 * non-associative operators.
 */
function operatorOptions(spec: ParseFile["operators"]): Options {
  if (spec === undefined) return {};
  if (typeof spec === "string" || Array.isArray(spec)) return { operators: spec };
  const customOperators: OperatorDef[] = spec.custom.map((d) => ({
    ...(/^[A-Za-z_]/.test(d.token) ? { keyword: d.token } : { symbol: d.token }),
    kind: d.fixity,
    bindingPower: d.binding_power,
    associativity: d.associativity === "right" ? "right" : "left",
    inputTypes: d.input_types,
    returnType: d.result_type,
    fn: () => null,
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

function load<T>(path: string): T {
  return JSON.parse(readFileSync(path, "utf8")) as T;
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
  const reason = xfails?.typescript;
  if (reason === undefined) {
    check();
    return;
  }
  const xfail = `typescript: ${reason}`;
  let failed = false;
  try {
    check();
  } catch {
    failed = true;
  }
  if (!failed) throw new Error(`marked xfail for typescript but passed; remove the marker: ${xfail}`);
}

describe("conformance: parse", () => {
  const paths = files("parse");
  expect(paths.length).toBeGreaterThan(0);
  for (const path of paths) {
    const f = load<ParseFile>(path);
    const engine = loadSchema(f.schema, operatorOptions(f.operators));
    describe(path.split("/").pop() as string, () => {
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
              expect(isAminoError(result.error)).toBe(true);
              expect(result.error.code).toBe(c.error);
            }
          });
        });
      }
    });
  }
});

describe("conformance: eval", () => {
  const paths = files("eval");
  expect(paths.length).toBeGreaterThan(0);
  for (const path of paths) {
    const f = load<EvalFile>(path);
    const functions = Object.fromEntries(Object.entries(f.functions ?? {}).map(([name, impl]) => [name, TEST_FUNCTIONS[impl]]));
    const records = f.records.map((r) => ({ ...r }));
    for (const rt of f.record_text ?? []) {
      const r = records.find((x) => x.id === rt.id);
      if (r !== undefined && rt.utf16 !== undefined) r[rt.field] = String.fromCharCode(...rt.utf16);
    }
    describe(path.split("/").pop() as string, () => {
      for (const c of f.cases) {
        it(c.expression, () => {
          guarded(c.xfail, () => {
            const engine = loadSchema(f.schema, { functions });
            if (c.reject !== undefined) {
              let error: unknown;
              try {
                engine.compile([{ id: "q", expr: c.expression }]).eval(records);
              } catch (e) {
                error = e;
              }
              if (error === undefined) throw new Error(`expected reject with ${c.reject}, got matches`);
              expect(isAminoError(error) ? error.code : String(error)).toBe(c.reject);
              return;
            }
            const compiled = engine.compile([{ id: "q", expr: c.expression }]);
            const got = compiled
              .eval(records)
              .filter((r) => r.matched.length === 1)
              .map((r) => r.id as number)
              .sort((a, b) => a - b);
            expect(got).toEqual(c.matches);
          });
        });
      }
    });
  }
});

describe("conformance: schema", () => {
  const paths = files("schema");
  expect(paths.length).toBeGreaterThan(0);
  for (const path of paths) {
    const f = load<SchemaFile>(path);
    describe(path.split("/").pop() as string, () => {
      for (const c of f.cases) {
        it(c.name, () => {
          guarded(c.xfail, () => {
            let error: unknown;
            try {
              loadSchema(c.schema);
            } catch (e) {
              error = e;
            }
            if (c.expect === "accept") {
              if (error !== undefined) throw new Error(`expected accept, got ${String(error)}`);
            } else {
              if (error === undefined) throw new Error(`expected reject with ${c.error}, got accept`);
              expect(isAminoError(error)).toBe(true);
              expect(isAminoError(error) ? error.code : undefined).toBe(c.error);
            }
          });
        });
      }
    });
  }
});
