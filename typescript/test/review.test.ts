/**
 * Behaviour the review of the WebAssembly package found broken: record encoding that depended on the runtime, presets,
 * schema text the encoder rewrote, constructors and methods the old package had, limits, and freeing.
 */
import { afterEach, beforeEach, describe, expect, it } from "vitest";

import * as browser from "../src/browser-node.js";
import * as full from "../src/full-node.js";
import {
  AminoError,
  CompiledRules,
  Expression,
  type FunctionDef,
  type MatchResult,
  type Node,
  Schema,
  loadSchema,
  parseSchema,
} from "../src/full-node.js";
import * as validator from "../src/validator-node.js";

function code(fn: () => unknown): string {
  try {
    fn();
  } catch (e) {
    if (e instanceof AminoError || e instanceof validator.AminoError) return e.code;
    throw e;
  }
  return "";
}

const native = JSON as unknown as { rawJSON?: unknown; isRawJSON?: unknown };
const saved = { rawJSON: native.rawJSON, isRawJSON: native.isRawJSON };

for (const withRaw of [true, false]) {
  describe(`record encoding ${withRaw ? "with" : "without"} JSON.rawJSON`, () => {
    beforeEach(() => {
      if (!withRaw) {
        native.rawJSON = undefined;
        native.isRawJSON = undefined;
      }
    });
    afterEach(() => {
      native.rawJSON = saved.rawJSON;
      native.isRawJSON = saved.isRawJSON;
    });

    for (const mode of ["strict", "loose"] as const) {
      it(`reads the record's own fields and never calls toJSON (${mode})`, () => {
        const engine = loadSchema("x: Int", { decisionsMode: mode });
        const record = {
          x: 1,
          toJSON() {
            return { x: 2 };
          },
        };
        expect(engine.eval([{ id: "r", expr: "x = 1" }], record).matched).toEqual(["r"]);
      });

      it(`does not let a Date pass as a string (${mode})`, () => {
        const engine = loadSchema("d: Str?", { decisionsMode: mode });
        const run = (): MatchResult => engine.eval([{ id: "r", expr: "d is missing" }], { d: new Date(0) });
        if (mode === "strict") expect(code(run)).toBe("record_validation");
        else expect(run().matched).toEqual(["r"]);
      });

      it(`treats a symbol or a function in a declared field as present and not conforming (${mode})`, () => {
        const engine = loadSchema("s: Str?", { decisionsMode: mode });
        for (const value of [Symbol("s"), () => "s"]) {
          const run = (): MatchResult => engine.eval([{ id: "r", expr: "s is missing" }], { s: value });
          if (mode === "strict") expect(code(run)).toBe("record_validation");
          else expect(run().diagnostics?.map((d) => d.field)).toEqual(["s"]);
        }
      });

      it(`writes every array position and ignores undeclared holes (${mode})`, () => {
        const engine = loadSchema("x: Int\nxs: List[Int?]?", { decisionsMode: mode });
        const holes = [, 1];
        expect(engine.eval([{ id: "r", expr: "x = 1" }], { x: 1, junk: holes }).matched).toEqual(["r"]);
        expect(engine.eval([{ id: "r", expr: "xs is not missing" }], { x: 1, xs: holes }).matched).toEqual(["r"]);
      });
    }

    it("keeps exact integers", () => {
      const engine = loadSchema("n: Int");
      expect(engine.eval([{ id: "r", expr: "n = 1152921504606846976" }], { n: 2 ** 60 }).matched).toEqual(["r"]);
      expect(engine.eval([{ id: "r", expr: "n = 9007199254740993" }], { n: 9007199254740993n }).matched).toEqual(["r"]);
    });
  });
}

describe("presets", () => {
  for (const [name, entry] of [
    ["full", full],
    ["browser", browser],
    ["validator", validator],
  ] as const) {
    it(`${name}: keeps an explicit list apart from a named preset`, () => {
      expect(code(() => entry.loadSchema("v: Int", { operators: ["standard"] }))).toBe("config");
      expect(code(() => entry.loadSchema("v: Int", { operators: [""] }))).toBe("config");
      expect(code(() => entry.loadSchema("v: Int", { operators: "" as "standard" }))).toBe("config");
      const empty = entry.loadSchema("v: Int", { operators: [] });
      const rejected = empty.validate("v = 1");
      expect(rejected.ok === false && rejected.error.code).toBe("unknown_operator");
      expect(empty.validate("v is missing").ok).toBe(true);
      expect(entry.loadSchema("v: Int", { operators: ["="] }).validate("v = 1").ok).toBe(true);
      expect(entry.loadSchema("v: Int", { operators: "standard" }).validate("v = 1").ok).toBe(true);
    });
  }
});

describe("schema text", () => {
  const lone = `x: Str {oneOf: ['a${String.fromCharCode(0xd800)}']}`;
  for (const [name, entry] of [
    ["full", full],
    ["browser", browser],
    ["validator", validator],
  ] as const) {
    it(`${name}: rejects a lone surrogate instead of rewriting it`, () => {
      expect(code(() => entry.loadSchema(lone))).toBe("schema_parse");
    });
  }
  it("parseSchema rejects a lone surrogate too", () => {
    expect(code(() => parseSchema(lone))).toBe("schema_parse");
    expect(code(() => browser.parseSchema(lone))).toBe("schema_parse");
  });
  it("refuses a lone surrogate in a registration", () => {
    expect(code(() => loadSchema("x: Int", { types: [{ name: `t${String.fromCharCode(0xdc00)}`, base: "Str", validator: () => true }] }))).toBe(
      "config",
    );
  });
});

describe("the old public API", () => {
  it("new Schema() is an empty schema", () => {
    const s = new Schema();
    expect(s.export()).toBe("");
    expect(s.fields).toEqual([]);
    s.validate(new Set());
  });

  it("export writes what the arrays hold, and validate rebuilds the lookups", () => {
    const s = parseSchema("a: Int {min: 0.0}\nstruct P { x: Int }");
    expect(s.export()).toBe("struct P { x: Int }\na: Int {min: 0.0}");
    const a = s.fields[0];
    if (a === undefined) throw new Error("no field");
    a.constraints["min"] = 2.5;
    a.optional = true;
    s.fields.push({ name: "p", kind: "Custom", typeName: "P", elementTypes: [], constraints: {}, optional: false });
    expect(s.export()).toBe("struct P { x: Int }\na: Int? {min: 2.5}\np: P");
    expect(s.lookup("p.x")).toBeUndefined();
    s.validate(new Set());
    expect(s.lookup("p.x")?.typeName).toBe("Int");
    expect(loadSchema(s.export()).exportSchema()).toBe(s.export());
  });

  it("Schema.validate checks names, references, and cycles", () => {
    const failure = (text: string, types: string[] = []): [string, string | undefined] => {
      try {
        parseSchema(text).validate(new Set(types));
      } catch (e) {
        if (e instanceof AminoError) return [e.code, e.field];
        throw e;
      }
      return ["", undefined];
    };
    expect(failure("x: Nope")).toEqual(["schema_validation", "x"]);
    expect(failure("x: Nope", ["Nope"])).toEqual(["", undefined]);
    expect(failure("a: Int\na: Str")[0]).toBe("schema_validation");
    expect(failure("struct A { b: B }\nstruct B { a: A }")[0]).toBe("schema_validation");
  });

  it("new CompiledRules(engine, [], {}) validates records and matches nothing", () => {
    const engine = loadSchema("x: Int", { decisionsMode: "strict" });
    const rules = new CompiledRules(engine, [], {});
    expect(rules.evalOne({ x: 1 })).toMatchObject({ matched: [], excluded: [], warnings: [] });
    expect(code(() => rules.evalOne({ x: "no" }))).toBe("record_validation");
  });

  it("new CompiledRules(engine, rules, config) takes rules written as functions", () => {
    const seen: [Record<string, unknown>, Record<string, unknown>][] = [];
    const engine = loadSchema("x: Int\ny: Int\nf: (n: Int) -> Int", { functions: { f: (n) => n } });
    const rules = new CompiledRules(
      engine,
      [
        {
          id: "r",
          fn: (record, functions) => {
            seen.push([record, functions]);
            return record["x"] === 1;
          },
          meta: { ordering: 1 },
        },
        { id: "never", fn: () => 1 },
        {
          id: "boom",
          fn: () => {
            throw new RangeError("no");
          },
        },
      ],
      {},
    );
    const result = rules.evalOne({ x: 1, y: "bad", extra: true });
    expect(result.matched).toEqual(["r"]);
    expect(result.diagnostics?.map((d) => d.field)).toEqual(["y"]);
    expect(seen[0]?.[0]).toEqual({ x: 1, extra: true });
    expect(Object.keys(seen[0]?.[1] ?? {})).toEqual(["f"]);
    expect(rules.outcomes([{ x: 2, y: 1 }])[0]).toEqual({
      r: { kind: "value", value: false },
      never: { kind: "value", value: 1 },
      boom: { kind: "error", code: "evaluation", message: "RangeError: no" },
    });
    const score = new CompiledRules(engine, [{ id: "a", fn: () => 2 }, { id: "b", fn: () => true }], { mode: "score" });
    expect(score.evalOne({ x: 1, y: 1 }).score).toBe(3);
    expect(code(() => new CompiledRules(engine, [{ id: "bad" } as never], {}))).toBe("config");
    rules.free();
    expect(code(() => rules.evalOne({ x: 1, y: 1 }))).toBe("config");
    const empty = new CompiledRules(engine, [], {});
    empty.free();
    expect(code(() => empty.evalOne({ x: 1, y: 1 }))).toBe("config");
  });

  it("export reflects a constraint list changed in place", () => {
    const s = parseSchema("x: Int {oneOf: [1, 2]}\ncode: Str {oneOf: ['a', 'b']}");
    (s.fields[0]?.constraints["oneOf"] as number[]).pop();
    (s.fields[1]?.constraints["oneOf"] as string[]).splice(0, 1, "z");
    s.validate(new Set());
    expect(s.export()).toBe("x: Int {oneOf: [1]}\ncode: Str {oneOf: ['z', 'b']}");
    const reloaded = loadSchema(s.export());
    expect(reloaded.eval([{ id: "r", expr: "x = 2" }], { x: 2, code: "z" }).matched).toEqual([]);
    expect(reloaded.eval([{ id: "r", expr: "code = 'a'" }], { x: 1, code: "a" }).matched).toEqual([]);
    expect(reloaded.eval([{ id: "r", expr: "x = 1 and code = 'z'" }], { x: 1, code: "z" }).matched).toEqual(["r"]);
  });

  it("new Expression(root, schema, types) takes a map or an object with base()", () => {
    const root: Node = { node: "variable", name: "c", type: "email" };
    const schema = new Schema();
    expect(new Expression(root, schema, { base: (n: string) => (n === "email" ? "Str" : n) }).baseType("email")).toBe("Str");
    expect(new Expression(root, schema, new Map([["email", "Str"]])).baseType("email")).toBe("Str");
    expect(new Expression(root, schema).baseType("email")).toBe("email");
  });

  it("old MatchResult and FunctionDef literals still type-check", () => {
    const result: MatchResult = { id: 1, matched: [], excluded: [], score: null, warnings: [] };
    const fn: FunctionDef = { name: "f", params: [], returnType: "Int" };
    expect([result.matched, fn.returnType]).toEqual([[], "Int"]);
  });
});

describe("limits", () => {
  it("refuses limits that are not positive 32-bit integers before they reach the core", () => {
    for (const options of [{ maxLength: 4294967298 }, { maxLength: 1.5 }, { maxDepth: 0 }, { maxDepth: Number.NaN }, { maxLength: -1 }]) {
      expect(code(() => loadSchema("x: Int", options)), JSON.stringify(options)).toBe("config");
      expect(code(() => validator.loadSchema("x: Int", options))).toBe("config");
    }
    expect(code(() => loadSchema("x: Int", { maxLength: 1_000_001 }))).toBe("config");
    expect(code(() => loadSchema("x: Int", { maxLength: 1_000_000, maxDepth: 250 }))).toBe("");
  });
});

describe("freeing", () => {
  it("is harmless twice, and makes later use an AminoError", () => {
    const engine = loadSchema("x: Int");
    const compiled = engine.compile([{ id: "r", expr: "x = 1" }]);
    engine.free();
    engine.free();
    expect(code(() => compiled.evalOne({ x: 1 }))).toBe("config");
    expect(code(() => engine.parse("x = 1"))).toBe("config");
    compiled.free();
    compiled.free();
    const v = validator.loadSchema("x: Int");
    v.free();
    v.free();
    expect(code(() => v.validate("x = 1"))).toBe("config");
  });
  it("can free compiled rules first", () => {
    const engine = loadSchema("x: Int");
    const compiled = engine.compile([{ id: "r", expr: "x = 1" }]);
    compiled.free();
    expect(code(() => compiled.evalOne({ x: 1 }))).toBe("config");
    expect(engine.eval([{ id: "r", expr: "x = 1" }], { x: 1 }).matched).toEqual(["r"]);
  });
});
