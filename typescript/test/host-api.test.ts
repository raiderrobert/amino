/**
 * The checks in ../tests/hosts keep the Python, npm, and Go packages alike where SPEC.md leaves behavior to hosts.
 */
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { describe, expect, it } from "vitest";

import { AminoError, type Field, loadSchema, type OperatorDef, parseSchema, type TypeDef } from "../src/full-node.js";

const CHECKS = join(__dirname, "..", "..", "tests", "hosts");

interface Operator {
  symbol?: string;
  keyword?: string;
  kind?: string;
  binding_power?: number;
  associativity?: string;
  input_types?: string[];
  return_type?: string;
}

interface RegistrationCase {
  name: string;
  operators?: Operator[];
  types?: { name: string; base: string }[];
  functions?: string[];
  parse?: string;
  error?: string;
  type?: string;
  parse_error?: string;
}

interface Edit {
  field?: string;
  struct?: string;
  function?: string;
  param?: string;
  name?: string;
  type?: string;
  result?: string;
  constraint?: string;
  value?: unknown;
  remove?: string;
}

interface ExportCase {
  name: string;
  schema: string;
  edits: Edit[];
  export?: string;
  error?: string;
}

function codeOf(fn: () => unknown): string {
  try {
    fn();
  } catch (e) {
    if (e instanceof AminoError) return e.code;
    throw e;
  }
  return "";
}

describe("registration", () => {
  const f = JSON.parse(readFileSync(join(CHECKS, "registration.json"), "utf8")) as { schema: string; cases: RegistrationCase[] };
  for (const c of f.cases) {
    it(c.name, () => {
      const customOperators = (c.operators ?? []).map((d) => {
        const def: Record<string, unknown> = { fn: () => true };
        if (d.symbol !== undefined) def["symbol"] = d.symbol;
        if (d.keyword !== undefined) def["keyword"] = d.keyword;
        if (d.kind !== undefined) def["kind"] = d.kind;
        if (d.binding_power !== undefined) def["bindingPower"] = d.binding_power;
        if (d.associativity !== undefined) def["associativity"] = d.associativity;
        if (d.input_types !== undefined) def["inputTypes"] = d.input_types;
        if (d.return_type !== undefined) def["returnType"] = d.return_type;
        return def as unknown as OperatorDef;
      });
      const types = (c.types ?? []).map((t) => ({ ...t, validator: () => true }) as unknown as TypeDef);
      const functions = Object.fromEntries((c.functions ?? []).map((n) => [n, () => 1]));
      let engine: ReturnType<typeof loadSchema> | undefined;
      const loadCode = codeOf(() => {
        engine = loadSchema(f.schema, { customOperators, types, functions });
      });
      expect(loadCode).toBe(c.error ?? "");
      if (engine === undefined || c.parse === undefined) return;
      const result = engine.validate(c.parse);
      if (c.parse_error !== undefined) {
        expect(result.ok ? "" : result.error.code).toBe(c.parse_error);
      } else {
        expect(result.ok ? result.type : result.error.message).toBe(c.type);
      }
    });
  }
});

describe("export", () => {
  const f = JSON.parse(readFileSync(join(CHECKS, "export.json"), "utf8")) as { cases: ExportCase[] };
  for (const c of f.cases) {
    it(c.name, () => {
      const s = parseSchema(c.schema);
      for (const e of c.edits) {
        if (e.field !== undefined) {
          const [first, second] = e.field.split(".");
          const fields: Field[] = second === undefined ? s.fields : (s.structs.find((st) => st.name === first)?.fields ?? []);
          const target = fields.find((x) => x.name === (second ?? first));
          if (target === undefined) throw new Error(`no field ${e.field}`);
          if (e.name !== undefined) target.name = e.name;
          if (e.type !== undefined) target.typeName = e.type;
          if (e.constraint !== undefined) target.constraints[e.constraint] = e.value;
          if (e.remove !== undefined) delete target.constraints[e.remove];
        } else if (e.struct !== undefined) {
          const st = s.structs.find((x) => x.name === e.struct);
          if (st !== undefined && e.name !== undefined) st.name = e.name;
        } else if (e.function !== undefined) {
          const fn = s.functions.find((x) => x.name === e.function);
          if (fn === undefined) throw new Error(`no function ${e.function}`);
          if (e.param !== undefined) {
            const p = fn.params.find((x) => x.name === e.param);
            if (p !== undefined && e.name !== undefined) p.name = e.name;
          } else if (e.result !== undefined) {
            fn.returnType = e.result;
          } else if (e.name !== undefined) {
            fn.name = e.name;
          }
        }
      }
      if (c.error !== undefined) {
        expect(codeOf(() => s.export())).toBe(c.error);
      } else {
        expect(s.export()).toBe(c.export);
      }
    });
  }
});

describe("nesting and operator levels", () => {
  const levels = (n: number): OperatorDef[] =>
    Array.from({ length: n }, (_, i) => ({
      keyword: `op${i}`,
      bindingPower: 50 + i,
      associativity: "left" as const,
      inputTypes: ["Int", "Int"],
      returnType: "Int",
      fn: (a: unknown) => a,
    }));
  const deepest = (n: number, depth: number): string =>
    (Array.from({ length: n }, (_, i) => `a op${i} `).join("") + "(").repeat(depth) + "a" + ")".repeat(depth) + " > 0";

  for (const [n, depth] of [
    [15, 100],
    [11, 125],
    [3, 250],
    [0, 250],
  ] as const) {
    it(`${n} custom levels run the deepest expressions at a maximum depth of ${depth}`, () => {
      const engine = loadSchema("a: Int", { customOperators: levels(n), maxDepth: depth, maxLength: 1_000_000 });
      for (const text of [deepest(n, depth), "(".repeat(depth) + "a" + ")".repeat(depth) + " > 0"]) {
        expect(engine.eval([{ id: "r", expr: text }], { a: 1 }).matched).toEqual(["r"]);
      }
    });
  }

  for (const [n, depth] of [
    [16, 100],
    [12, 125],
    [4, 250],
    [64, 50],
  ] as const) {
    it(`${n} custom levels at a maximum depth of ${depth} need more stack than the build has, so the engine is refused`, () => {
      expect(codeOf(() => loadSchema("a: Int", { customOperators: levels(n), maxDepth: depth }))).toBe("config");
    });
  }
});
