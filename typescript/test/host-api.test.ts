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
  const options = (n: number, maxDepth: number) => ({
    customOperators: levels(n),
    maxDepth,
    maxLength: 1_000_000,
    functions: { f: (x: unknown) => x },
  });
  const schema = "a: Int\nf: (n: Int) -> Int";
  /** The largest maximum depth, up to 250, that an engine with n custom operator levels may have. */
  const deepest = (n: number): number => {
    let [lo, hi] = [0, 250];
    while (lo < hi) {
      const mid = Math.ceil((lo + hi) / 2);
      if (codeOf(() => loadSchema(schema, options(n, mid))) === "") lo = mid;
      else hi = mid - 1;
    }
    return lo;
  };

  // SPEC.md §6.6: an engine whose operators have at most 8 distinct binding powers supports the default maximum depth,
  // and so does any operator set the package accepts; a larger one is refused at every depth.
  for (const n of [0, 3, 4, 8, 15, 30]) {
    it(`${4 + n} distinct binding powers run the most deeply nested expressions their maximum depth allows`, () => {
      const depth = deepest(n);
      if (n === 0) expect(depth).toBe(250);
      if (4 + n <= 8) expect(depth).toBeGreaterThanOrEqual(100);
      if (depth === 0) {
        expect(codeOf(() => loadSchema(schema, options(n, 1)))).toBe("config");
        return;
      }
      expect(depth).toBeGreaterThanOrEqual(100);
      if (depth < 250) expect(codeOf(() => loadSchema(schema, options(n, depth + 1)))).toBe("config");
      const engine = loadSchema(schema, options(n, depth));
      const head = Array.from({ length: n }, (_, i) => `a op${i} `).join("");
      for (const text of [
        "(".repeat(depth) + "a" + ")".repeat(depth) + " > 0",
        "f(".repeat(depth) + "a" + ")".repeat(depth) + " > 0",
        `${head}(`.repeat(depth) + "a" + ")".repeat(depth) + " > 0",
        `a > 0 or ${head}a > 0 and (`.repeat(depth) + "a > 0" + ")".repeat(depth),
      ]) {
        expect(engine.eval([{ id: "r", expr: text }], { a: 1 }).matched).toEqual(["r"]);
      }
      const mistyped = `a > 0 or a > 0 and ${head}a = (`.repeat(depth) + "a" + ")".repeat(depth);
      expect(codeOf(() => engine.parse(mistyped))).toBe("type_mismatch");
    });
  }
});
