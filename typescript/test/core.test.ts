/**
 * The thin layer the public API is built on: records built from JavaScript values keep their exact numbers, records
 * stay bound to the engine that loaded them, outcomes cover expressions of any type, validation reports reach the
 * caller, and deep or long expressions stay within the WebAssembly stack.
 */
import { describe, expect, it } from "vitest";

import { CoreEvaluator } from "../src/core.js";
import { AminoError } from "../src/errors.js";
import { build, type Options } from "../src/registration.js";
import { runtime as browser } from "../src/runtime/browser-node.js";
import { runtime as full } from "../src/runtime/full-node.js";

for (const [name, runtime] of [
  ["full", full],
  ["browser", browser],
] as const) {
  const engine = (schema: string, options: Options = {}): CoreEvaluator => {
    const built = build(schema, options, true);
    return new CoreEvaluator(new runtime.Engine(...built.args), built.callables);
  };
  const code = (fn: () => unknown): string => {
    try {
      fn();
    } catch (e) {
      if (e instanceof AminoError) return e.code;
      throw e;
    }
    return "";
  };

  describe(name, () => {
    it("keeps exact numbers", () => {
      const ints = engine("n: Int?\nf: Float?");
      const big = 2 ** 60;
      expect(JSON.stringify(big)).toBe("1152921504606847000");
      expect(ints.compile("n = 1152921504606846976").filter([{ n: big }])).toEqual([true]);
      expect(ints.compile("n = 1152921504606847000").filter([{ n: big }])).toEqual([false]);
      expect(ints.compile("n = 9007199254740993").filter([{ n: 9007199254740993n }])).toEqual([true]);
      expect(ints.compile("n = 9007199254740993").filter('[{"n": 9007199254740993}]')).toEqual([true]);
      expect(ints.compile("f = 9007199254740992").filter('[{"f": 9007199254740993}]')).toEqual([true]);
      expect(ints.compile("f is missing").filter([{ f: Infinity }])).toEqual([true]);
      expect(ints.validateRecord({ f: Infinity })).toEqual({ ok: true, warnings: ["f"] });
      expect(ints.compile("n").outcomes([{ n: 5 }, {}, { n: 9007199254740993n }])).toEqual([
        { kind: "value", value: 5 },
        { kind: "unknown" },
        { kind: "value", value: 9007199254740993n },
      ]);
      expect(code(() => ints.compile("n").filter([{ n: 5 }]))).toBe("type_mismatch");
      const negative = ints.compile("f").outcomes([{ f: -0 }])[0];
      expect(negative?.kind).toBe("value");
      expect(negative?.kind === "value" && Object.is(negative.value, 0)).toBe(true);
      const zero = ints.compile("f").outcomes('[{"f": -0.0}, {"f": -1e-400}]')[1];
      expect(zero?.kind === "value" && Object.is(zero.value, 0)).toBe(true);
    });

    it("binds records to their engine and reports validation", () => {
      const x = engine("x: Int");
      const min = engine("x: Int {min: 5}");
      const loaded = x.load([{ x: 3 }]);
      expect(x.compile("x = 3").filter(loaded)).toEqual([true]);
      expect(code(() => min.compile("x = 3").filter(loaded))).toBe("config");
      expect(min.load([{ x: 3 }]).reports()).toEqual([{ ok: true, warnings: ["x"] }]);
      const strict = engine("x: Int {min: 5}", { decisionsMode: "strict" });
      const rejected = strict.load([{ x: 3 }, { x: 7 }]);
      expect(rejected.reports()[0]).toMatchObject({ ok: false, code: "record_validation", paths: ["x"] });
      expect(strict.compile("x = 7").outcomes(rejected).map((o) => o.kind)).toEqual(["rejected", "value"]);
    });

    it("ignores undeclared values with no JSON form, with or without JSON.rawJSON", () => {
      const x = engine("x: Int");
      const cyclic: Record<string, unknown> = { x: 1 };
      cyclic["self"] = cyclic;
      let deep: unknown = 1;
      for (let i = 0; i < 200; i++) deep = [deep];
      const native = JSON as unknown as { rawJSON?: unknown };
      const rawJSON = native.rawJSON;
      try {
        for (const withRaw of [true, false]) {
          native.rawJSON = withRaw ? rawJSON : undefined;
          expect(x.compile("x = 1").filter([cyclic, { x: 1, junk: deep }])).toEqual([true, true]);
          expect(x.compile("x is missing").filter([{ x: deep }])).toEqual([true]);
          expect(x.compile("x = 1152921504606846976").filter([{ x: 2 ** 60 }])).toEqual([true]);
        }
      } finally {
        native.rawJSON = rawJSON;
      }
    });

    it("keeps deep and long expressions within the stack", () => {
      const limits = engine("a: Bool", { maxDepth: 250, maxLength: 1_000_000 });
      const nested = "a or a and not a = (".repeat(125) + "a" + ")".repeat(125);
      let chain = "a";
      while (chain.length < 999_990) chain += " or a";
      for (const text of [nested, chain]) {
        expect(limits.validate(text)).toEqual({ ok: true, type: "Bool" });
        expect(limits.compile(text).outcomes([{ a: true }])[0]?.kind).toBe("value");
      }
    });
  });
}
