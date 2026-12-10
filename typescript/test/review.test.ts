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

  it("export keeps float literals that an edit kept, so they read back as the same numbers", () => {
    const s = parseSchema(
      "x: Float {oneOf: [1000000000000000128.0, 2.0]}\ny: Float {oneOf: [100000000000000000000.0, 2.0]}\nz: Float {oneOf: [1, 2.5], min: 0.0}",
    );
    for (const f of s.fields.slice(0, 2)) (f.constraints["oneOf"] as number[]).pop();
    const z = s.fields[2]?.constraints as Record<string, unknown>;
    (z["oneOf"] as number[]).reverse();
    (z["oneOf"] as number[]).push(3);
    z["min"] = 1;
    s.validate(new Set());
    expect(s.export()).toBe(
      "x: Float {oneOf: [1000000000000000100.0]}\ny: Float {oneOf: [100000000000000000000.0]}\nz: Float {oneOf: [2.5, 1, 3.0], min: 1.0}",
    );
    const reloaded = loadSchema(s.export(), { decisionsMode: "strict" });
    const record = { x: 1000000000000000128n, y: 1e20, z: 3 };
    expect(reloaded.eval([{ id: "r", expr: "x > 0.0 and y > 0.0 and z > 0.0" }], record).matched).toEqual(["r"]);
    expect(code(() => reloaded.eval([{ id: "r", expr: "x > 0.0" }], { ...record, z: 2 }))).toBe("record_validation");
  });

  it("export writes a new number so it reads back as the same number, and refuses what schema text cannot say", () => {
    const s = parseSchema("n: Int {oneOf: [1]}\nf: Float");
    (s.fields[0]?.constraints["oneOf"] as unknown[]).push(2 ** 60, 2n ** 62n);
    s.fields[1]!.constraints["max"] = 2 ** 70;
    s.validate(new Set());
    expect(s.export()).toBe("n: Int {oneOf: [1, 1152921504606846976, 4611686018427387904]}\nf: Float {max: 1180591620717411300000.0}");
    const engine = loadSchema(s.export(), { decisionsMode: "strict" });
    expect(engine.eval([{ id: "r", expr: "n = 1152921504606846976" }], { n: 2 ** 60, f: 1 }).matched).toEqual(["r"]);
    expect(engine.eval([{ id: "r", expr: "f = 1180591620717411303424.0" }], { n: 1, f: 2 ** 70 }).matched).toEqual(["r"]);
    const edits: [string, (t: Schema) => void][] = [
      ["a quote", (t) => (t.fields[1]!.constraints["oneOf"] = ["it's"])],
      ["a newline", (t) => (t.fields[1]!.constraints["oneOf"] = ["a\nb"])],
      ["a lone surrogate", (t) => (t.fields[1]!.constraints["oneOf"] = ["\ud800"])],
      ["NaN", (t) => (t.fields[0]!.constraints["min"] = Number.NaN)],
      ["an object", (t) => (t.fields[0]!.constraints["min"] = {})],
      ["a field name", (t) => (t.fields[0]!.name = "n: Int\nm")],
      ["a constraint key", (t) => (t.fields[0]!.constraints["min: 1, max"] = 2)],
      ["a type", (t) => (t.fields[0]!.typeName = "Int {min: 1}")],
      ["a function name", (t) => t.functions.push({ name: "f g", params: [], returnType: "Int" })],
    ];
    for (const [what, edit] of edits) {
      const t = parseSchema("n: Int\ns: Str");
      edit(t);
      expect(code(() => t.export()), what).toBe("schema_validation");
    }
  });

  it("Engine.exportSchema() writes the schema the engine checks, whatever is done to engine.schema", () => {
    const engine = loadSchema("x: Float {oneOf: [1.0, 2.0]}");
    (engine.schema.fields[0]?.constraints["oneOf"] as number[]).pop();
    engine.schema.fields.push({ name: "y", kind: "Int", typeName: "Int", elementTypes: [], constraints: {}, optional: false });
    expect(engine.exportSchema()).toBe("x: Float {oneOf: [1.0, 2.0]}");
    expect(engine.eval([{ id: "r", expr: "x = 2.0" }], { x: 2 }).matched).toEqual(["r"]);
  });

  it("a function rule gets the values strict validation checked, read once and frozen", () => {
    const engine = loadSchema("struct P { n: Int }\nx: Int\np: P", { decisionsMode: "strict" });
    const reads = { id: 0, x: 0, n: 0 };
    const inner = {
      get n() {
        return ++reads.n === 1 ? 5 : "five";
      },
    };
    const record = {
      get id() {
        return ++reads.id === 1 ? "first" : "second";
      },
      get x() {
        return ++reads.x === 1 ? 1 : "not an Int";
      },
      p: inner,
      extra: "kept",
    };
    const seen: Record<string, unknown>[] = [];
    const rules = new CompiledRules(
      engine,
      [
        {
          id: "change",
          fn: (r) => {
            (r as { x: unknown }).x = "changed";
            return true;
          },
        },
        {
          id: "changeNested",
          fn: (r) => {
            (r["p"] as { n: unknown }).n = "changed";
            return true;
          },
        },
        {
          id: "look",
          fn: (r) => {
            seen.push(r);
            return typeof r["x"] === "number" && (r["p"] as { n: unknown }).n === 5;
          },
        },
        { id: "string", fn: (r) => typeof r["x"] === "string" },
      ],
      {},
    );
    const result = rules.evalOne(record);
    expect(result.matched).toEqual(["look"]);
    expect(result.id).toBe("first");
    expect(reads).toEqual({ id: 1, x: 1, n: 1 });
    expect(seen[0]).toEqual({ id: "first", x: 1, p: { n: 5 }, extra: "kept" });
    expect(rules.outcomes([{ x: 1, p: { n: 2 } }])[0]?.["change"]?.kind).toBe("error");
    const getter = { get x() { return "not an Int"; }, p: { n: 1 } };
    expect(code(() => rules.evalOne(getter))).toBe("record_validation");
  });

  it("a function rule gets a JSON.rawJSON value as the number the core read", () => {
    const raw = (JSON as unknown as { rawJSON?: (t: string) => unknown }).rawJSON;
    if (raw === undefined) return;
    const engine = loadSchema("big: Int\nsmall: Int", { decisionsMode: "strict" });
    const seen: unknown[] = [];
    const rules = new CompiledRules(engine, [{ id: "r", fn: (r) => seen.push(r["big"], r["small"]) > 0 }], {});
    expect(rules.evalOne({ big: raw("1234567890123456789"), small: raw("7") }).matched).toEqual(["r"]);
    expect(seen).toEqual([1234567890123456789n, 7]);
  });

  it("a callback that throws something with no text form is an evaluation error, and the engine keeps working", () => {
    const unprintable = {
      toString(): string {
        throw new Error("no text");
      },
    };
    const engine = loadSchema("x: Int\nf: (n: Int) -> Int", {
      functions: {
        f: (n) => {
          if (n === 1) throw unprintable;
          return n;
        },
      },
    });
    const compiled = engine.compile([{ id: "r", expr: "f(x) = 2" }]);
    const [first] = compiled.outcomes([{ x: 1 }]);
    expect(first?.["r"]).toMatchObject({ kind: "error", code: "evaluation" });
    expect((first?.["r"] as { message: string }).message).toContain("a value that cannot be shown as text");
    expect(compiled.evalOne({ x: 2 }).matched).toEqual(["r"]);
    const rules = new CompiledRules(engine, [{ id: "fn", fn: () => { throw unprintable; } }], {});
    expect(rules.outcomes([{ x: 2 }])[0]?.["fn"]).toEqual({ kind: "error", code: "evaluation", message: "a value that cannot be shown as text" });
  });

  it("an operator's kind and associativity must be ones the core knows", () => {
    const op = { symbol: "~~", bindingPower: 35, inputTypes: ["Int", "Int"], returnType: "Bool", fn: () => true };
    const bad = [
      { ...op, associativity: "sideways" },
      { ...op, associativity: "left\nT\tevil\tInt\t" },
      { ...op, inputTypes: "Int" },
    ];
    for (const def of bad) expect(code(() => loadSchema("x: Int", { customOperators: [def as never] })), JSON.stringify(def)).toBe("config");
    expect(code(() => loadSchema("x: Int", { customOperators: [{ ...op, kind: "postfix" } as never] }))).toBe("operator_conflict");
    expect(loadSchema("x: Int", { customOperators: [op] }).eval([{ id: "r", expr: "x ~~ 1" }], { x: 1 }).matched).toEqual(["r"]);
  });

  it("export writes a bigint so it reads back as the same number, or refuses it when no literal can", () => {
    const s = parseSchema("x: Float {oneOf: [1.0]}\nn: Int {oneOf: [1], max: 5}\nname: Str {maxLength: 3}");
    (s.fields[0]?.constraints["oneOf"] as unknown[]).push(2n ** 70n);
    s.fields[1]!.constraints["max"] = 2n ** 70n;
    s.validate(new Set());
    expect(s.export()).toBe(
      "x: Float {oneOf: [1.0, 1180591620717411303424.0]}\nn: Int {oneOf: [1], max: 1180591620717411303424.0}\nname: Str {maxLength: 3}",
    );
    const reloaded = loadSchema(s.export(), { decisionsMode: "strict" });
    expect(reloaded.eval([{ id: "r", expr: "x > 1.0" }], { x: 2n ** 70n, n: 1, name: "a" }).matched).toEqual(["r"]);
    const refused: [string, (t: Schema) => void][] = [
      ["a bigint no float holds exactly", (t) => (t.fields[0]?.constraints["oneOf"] as unknown[]).push(2n ** 70n + 1n)],
      ["an integer past the Int range in an Int oneOf", (t) => (t.fields[1]?.constraints["oneOf"] as unknown[]).push(2n ** 63n)],
      ["a fraction in an Int oneOf", (t) => (t.fields[1]?.constraints["oneOf"] as unknown[]).push(1.5)],
      ["an integer past the Int range in a length", (t) => (t.fields[2]!.constraints["maxLength"] = 2n ** 64n)],
      ["a fraction in a length", (t) => (t.fields[2]!.constraints["maxLength"] = 2.5)],
    ];
    for (const [what, edit] of refused) {
      const t = parseSchema("x: Float {oneOf: [1.0]}\nn: Int {oneOf: [1]}\nname: Str {maxLength: 3}");
      edit(t);
      expect(code(() => t.export()), what).toBe("schema_validation");
    }
    const types = [
      { name: "price", base: "Float" as const, validator: () => true },
      { name: "qty", base: "Int" as const, validator: () => true },
    ];
    const engine = loadSchema("p: price {oneOf: [1.0]}\nq: qty {oneOf: [1]}", { types });
    (engine.schema.fields[0]?.constraints["oneOf"] as unknown[]).push(2n ** 70n);
    expect(engine.schema.export()).toBe("p: price {oneOf: [1.0, 1180591620717411303424.0]}\nq: qty {oneOf: [1]}");
    const strict = loadSchema(engine.schema.export(), { types, decisionsMode: "strict" });
    expect(strict.eval([{ id: "r", expr: "p is not missing" }], { p: 2n ** 70n, q: 1 }).matched).toEqual(["r"]);
    expect(code(() => strict.eval([{ id: "r", expr: "p is not missing" }], { p: 2, q: 1 }))).toBe("record_validation");
    (engine.schema.fields[1]?.constraints["oneOf"] as unknown[]).push(2n ** 70n);
    expect(code(() => engine.schema.export())).toBe("schema_validation");
    const unknown = parseSchema("p: price {oneOf: [1.0]}");
    (unknown.fields[0]?.constraints["oneOf"] as unknown[]).push(2n ** 70n);
    expect(unknown.export()).toBe("p: price {oneOf: [1.0, 1180591620717411303424.0]}");
  });

  it("export never writes a float for a length or item count, whatever it knows about the field's type", () => {
    const text = "x: email {maxLength: 3}\ns: Str {minLength: 1}\nt: List[Int] {maxItems: 2}\ny: price {min: 1}\nf: Float {oneOf: [1.0]}";
    const refused: [string, (t: Schema) => void][] = [
      ["an integer too large for Int in a custom type's maxLength", (t) => (t.fields[0]!.constraints["maxLength"] = 2n ** 70n)],
      ["a large number in a custom type's exactLength", (t) => (t.fields[0]!.constraints["exactLength"] = 2 ** 70)],
      ["a fraction in a custom type's maxLength", (t) => (t.fields[0]!.constraints["maxLength"] = 2.5)],
      ["a negative minLength", (t) => (t.fields[1]!.constraints["minLength"] = -1)],
      ["an integer too large for Int in maxItems", (t) => (t.fields[2]!.constraints["maxItems"] = 2n ** 64n)],
      ["a fraction in minItems", (t) => (t.fields[2]!.constraints["minItems"] = 0.5)],
      ["a bigint past every float in a Float oneOf", (t) => (t.fields[4]?.constraints["oneOf"] as unknown[]).push(2n ** 1024n)],
      ["a bigint past every float in a custom type's bound", (t) => (t.fields[3]!.constraints["min"] = -(2n ** 1024n))],
    ];
    for (const [what, edit] of refused) {
      const t = parseSchema(text);
      t.validate(new Set(["email", "price"]));
      edit(t);
      expect(code(() => t.export()), what).toBe("schema_validation");
    }
    const kept = parseSchema(text);
    kept.validate(new Set(["email", "price"]));
    kept.fields[0]!.constraints["maxLength"] = 2 ** 40;
    kept.fields[2]!.constraints["maxItems"] = 2n ** 62n;
    kept.fields[3]!.constraints["min"] = 2n ** 70n;
    expect(kept.export()).toBe(
      "x: email {maxLength: 1099511627776}\ns: Str {minLength: 1}\nt: List[Int] {maxItems: 4611686018427387904}\ny: price {min: 1180591620717411303424.0}\nf: Float {oneOf: [1.0]}",
    );
    const reloaded = loadSchema(kept.export(), {
      types: [{ name: "price", base: "Float", validator: () => true }],
      decisionsMode: "strict",
    });
    const record = { x: "a@example.com", s: "a", t: [1], y: 2n ** 70n, f: 1 };
    expect(reloaded.eval([{ id: "r", expr: "y is not missing" }], record).matched).toEqual(["r"]);
    expect(code(() => reloaded.eval([{ id: "r", expr: "y is not missing" }], { ...record, y: 2 ** 69 }))).toBe("record_validation");
  });

  it("a function rule gets every legal field name as an own property, __proto__ included", () => {
    const engine = loadSchema("struct P { __proto__: Int, hasOwnProperty: Int }\n__proto__: Int\nconstructor: Int\ntoString: Str\np: P", {
      decisionsMode: "strict",
    });
    const seen: Record<string, unknown>[] = [];
    const rules = new CompiledRules(engine, [{ id: "r", fn: (r) => seen.push(r) > 0 }], {});
    const record = JSON.parse('{"__proto__": 1, "constructor": 2, "toString": "s", "p": {"__proto__": 3, "hasOwnProperty": 4}, "extra": 5}');
    expect(rules.evalOne(record).matched).toEqual(["r"]);
    const r = seen[0] ?? {};
    expect(Object.getPrototypeOf(r)).toBe(Object.prototype);
    expect(Object.keys(r).sort()).toEqual(["__proto__", "constructor", "extra", "p", "toString"]);
    expect(Object.getOwnPropertyDescriptor(r, "__proto__")?.value).toBe(1);
    expect([r["constructor"], r["toString"], r["extra"]]).toEqual([2, "s", 5]);
    const p = r["p"] as Record<string, unknown>;
    expect(Object.getPrototypeOf(p)).toBe(Object.prototype);
    expect(Object.getOwnPropertyDescriptor(p, "__proto__")?.value).toBe(3);
    expect(p["hasOwnProperty"]).toBe(4);

    const loose = loadSchema("struct Q { v: Int, w: Int }\nstruct P { __proto__: Q }\np: P", { decisionsMode: "loose" });
    const looseSeen: Record<string, unknown>[] = [];
    const looseRules = new CompiledRules(loose, [{ id: "r", fn: (r) => looseSeen.push(r) > 0 }], {});
    const result = looseRules.evalOne(JSON.parse('{"p": {"__proto__": {"v": "bad", "w": 2}}}'));
    expect(result.diagnostics?.map((d) => d.field)).toEqual(["p.__proto__.v"]);
    const inner = Object.getOwnPropertyDescriptor(looseSeen[0]?.["p"], "__proto__")?.value as Record<string, unknown>;
    expect(inner).toEqual({ w: 2 });
    expect(Object.getPrototypeOf(looseSeen[0]?.["p"])).toBe(Object.prototype);

    const undeclared = loadSchema("x: Int");
    const undeclaredSeen: Record<string, unknown>[] = [];
    new CompiledRules(undeclared, [{ id: "r", fn: (r) => undeclaredSeen.push(r) > 0 }], {}).evalOne(
      JSON.parse('{"x": 1, "__proto__": {"polluted": true}}'),
    );
    expect(Object.getPrototypeOf(undeclaredSeen[0])).toBe(Object.prototype);
    expect(Object.getOwnPropertyDescriptor(undeclaredSeen[0], "__proto__")?.value).toEqual({ polluted: true });
    expect(({} as Record<string, unknown>)["polluted"]).toBeUndefined();

    const named = parseSchema("struct toString { a: Int }\nt: toString\nc: constructor");
    expect(named.fields.map((f) => f.kind)).toEqual(["Custom", "Custom"]);
  });

  it("evaluating, validating, and looking up fields in deeply shared structs takes time linear in the schema", () => {
    const depth = 20;
    const lines = ["struct S0 { v: Int }"];
    for (let i = 1; i <= depth; i++) lines.push(`struct S${i} { a: S${i - 1}?, b: S${i - 1}? }`);
    lines.push(`root: S${depth}?`, "x: Int");
    const text = lines.join("\n");
    const start = performance.now();
    const engine = loadSchema(text);
    expect(engine.eval([{ id: "r", expr: "x = 1" }], { x: 1 }).matched).toEqual(["r"]);
    expect(new CompiledRules(engine, [{ id: "f", fn: (r) => r["x"] === 1 }], {}).evalOne({ x: 1 }).matched).toEqual(["f"]);
    const parsed = parseSchema(text);
    parsed.validate(new Set());
    expect(parsed.lookup(`root${".b".repeat(depth)}.v`)?.typeName).toBe("Int");
    expect(engine.schema.lookup(`root${".a".repeat(depth)}.v`)?.typeName).toBe("Int");
    expect(engine.schema.lookup(`root${".a".repeat(depth)}.w`)).toBeUndefined();
    expect(performance.now() - start).toBeLessThan(1000);
    const cyclic = parseSchema("struct A { b: B? }\nstruct B { a: A? }\nr: A");
    expect([cyclic.lookup("r.b")?.typeName, cyclic.lookup("r.b.a")?.typeName, cyclic.lookup("r.b.a.b")]).toEqual(["B", "A", undefined]);
    expect(code(() => cyclic.validate(new Set()))).toBe("schema_validation");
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
