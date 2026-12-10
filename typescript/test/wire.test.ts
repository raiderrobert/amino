/**
 * Records reach the core in the binary form `src/wire.ts` writes. These cases check what that form has to get right
 * beyond what the corpus covers: batches larger than the writer's buffer, getters that evaluate or change the arrays
 * being written, strings that are not ASCII or not well formed, objects given for struct fields, integers at the
 * edges of the `Int` range, and the nesting depth at which the JSON text records used to be sent as stopped.
 */
import { describe, expect, it } from "vitest";

import { CoreEvaluator } from "../src/core.js";
import { loadSchema as loadBrowser } from "../src/browser-node.js";
import { CompiledRules, type FunctionRule, loadSchema as loadFull } from "../src/full-node.js";
import { build } from "../src/registration.js";
import { runtime as browserRuntime } from "../src/runtime/browser-node.js";
import { runtime as fullRuntime } from "../src/runtime/full-node.js";

const SCHEMA = "struct Meta { tier: Int, label: Str? }\nname: Str\nscore: Int?\nmeta: Meta?\nratio: Float?";

/** A schema whose field `a` nests `levels` structs, the innermost holding `v: Int`, and a record that fills it. */
function nested(levels: number): { schema: string; record: Record<string, unknown> } {
  const structs = Array.from({ length: levels }, (_, i) =>
    i === levels - 1 ? `struct S${i} { v: Int }` : `struct S${i} { n: S${i + 1} }`,
  );
  let value: Record<string, unknown> = { v: 1 };
  for (let i = 1; i < levels; i++) value = { n: value };
  return { schema: `${structs.join("\n")}\na: S0`, record: { a: value } };
}

/** An array whose element 0 is a getter that returns `value` after `change` runs on the array. */
function changing<T>(items: T[], value: T, change: (items: T[]) => void): T[] {
  Object.defineProperty(items, 0, {
    get() {
      change(items);
      return value;
    },
    enumerable: true,
    configurable: true,
  });
  return items;
}

for (const [entry, loadSchema, runtime] of [
  ["full", loadFull, fullRuntime],
  ["browser", loadBrowser, browserRuntime],
] as const) {
  describe(`${entry}: binary records`, () => {
    const engine = loadSchema(SCHEMA);
    const matches = (expr: string, records: Record<string, unknown>[]): boolean[] =>
      engine
        .compile([{ id: "r", expr }])
        .eval(records)
        .map((r) => r.matched.length === 1);
    const warnings = (record: Record<string, unknown>): string[] =>
      engine.compile([{ id: "r", expr: "name = name" }]).evalOne(record).warnings;

    it("writes batches larger than its buffer, then small ones, as one record at a time", () => {
      for (const size of [70_000, 1_500_000]) {
        const records = Array.from({ length: 40 }, (_, i) => ({
          id: i,
          name: (i % 2 === 0 ? "a" : "é").repeat(size / 40) + String(i),
          score: i,
        }));
        const rules = engine.compile([{ id: "r", expr: "score > 20 and name contains '9'" }]);
        const batch = rules.eval(records).map((r) => r.matched);
        expect(batch).toEqual(records.map((r) => rules.evalOne(r).matched));
        expect(batch.filter((m) => m.length === 1)).toHaveLength(2);
      }
      expect(matches("name = 'x'", [{ name: "x" }])).toEqual([true]);
    });

    it("gives the right answers when a getter evaluates another batch while one is being written", () => {
      const inner: boolean[][] = [];
      const record = {
        get name(): string {
          inner.push(matches("score = 2", [{ name: "b", score: 2 }, { name: "c", score: 3 }]));
          return "outer";
        },
        score: 1,
      };
      expect(matches("name = 'outer' and score = 1", [record, { name: "outer", score: 1 }])).toEqual([true, true]);
      expect(inner).toEqual([[true, false]]);
    });

    it("writes strings as UTF-8, and a string that is not well formed conforms to no type", () => {
      const long = "ü".repeat(70);
      expect(matches(`name = '${long}'`, [{ name: long }, { name: `${long}x` }])).toEqual([true, false]);
      expect(matches("name = 'a😀b'", [{ name: "a😀b" }])).toEqual([true]);
      expect(matches("name contains 'ö'", [{ name: "xöx" }, { name: "xox" }])).toEqual([true, false]);
      expect(warnings({ name: "a\ud800" })).toEqual([expect.stringContaining("'name'")]);
      expect(warnings({ name: `${long}\udc00` })).toEqual([expect.stringContaining("'name'")]);
      expect(warnings({ name: "ok", meta: { tier: 1, label: "\ud800" } })).toEqual([
        expect.stringContaining("'meta.label'"),
      ]);
      expect(warnings({ name: "ok", "\ud800": 1, extra: "\udfff" })).toEqual([]);
    });

    it("reads an object given for a struct field by its field names", () => {
      expect(
        matches("meta.tier = 2", [
          { name: "a", meta: { label: "x", tier: 2, other: [1, { deep: true }] } },
          { name: "b", meta: { tier: 3 } },
          {
            name: "c",
            meta: {
              get tier() {
                return 2;
              },
            },
          },
        ]),
      ).toEqual([true, false, true]);
      expect(matches("meta is missing", [{ name: "a", meta: null }, { name: "b" }, { name: "c", meta: {} }])).toEqual([
        true,
        true,
        true,
      ]);
      expect(warnings({ name: "a", meta: "oops" })).toEqual([expect.stringContaining("'meta'")]);
      expect(warnings({ name: "a", meta: [1] })).toEqual([expect.stringContaining("'meta'")]);
      expect(warnings({ name: "a", meta: {} })).toEqual([expect.stringContaining("'meta.tier'")]);
      expect(warnings({ name: "a", meta: { tier: 1.5, label: 2 } })).toEqual([
        expect.stringContaining("'meta.tier'"),
        expect.stringContaining("'meta.label'"),
      ]);
    });

    it("writes the length a list getter leaves, longer or shorter than when writing began", () => {
      const lists = loadSchema("xs: List[Int]\nsum: (xs: List[Int]) -> Int\ncount: (xs: List[Int]) -> Int", {
        functions: {
          sum: (xs) => (xs as number[]).reduce((a, b) => a + b, 0),
          count: (xs) => (xs as number[]).length,
        },
      });
      const rules = lists.compile([
        { id: "one", expr: "count(xs) = 1 and sum(xs) = 1" },
        { id: "three", expr: "count(xs) = 3 and sum(xs) = 6" },
      ]);
      const shorter = changing([0, 2], 1, (xs) => (xs.length = 1));
      const longer = changing([0, 2], 1, (xs) => xs.push(3));
      expect(rules.eval([{ xs: shorter }, { xs: longer }]).map((r) => [r.matched, r.warnings])).toEqual([
        [["one"], []],
        [["three"], []],
      ]);
    });

    it("writes the records a batch getter leaves, more or fewer than when writing began", () => {
      const rules = engine.compile([{ id: "r", expr: "score > 0" }]);
      const more = changing<Record<string, unknown>>([{}, { name: "b", score: 2 }], { name: "a", score: 1 }, (b) =>
        b.push({ name: "c", score: 3 }),
      );
      expect(rules.eval(more).map((r) => r.matched)).toEqual([["r"], ["r"], ["r"]]);
      const fewer = changing<Record<string, unknown>>([{}, { name: "b", score: 2 }], { name: "a", score: 1 }, (b) =>
        b.splice(1),
      );
      expect(rules.eval(fewer).map((r) => r.matched)).toEqual([["r"]]);
    });

    it("stops nesting where records sent as JSON text stopped, counting the array of records", () => {
      for (const levels of [125, 126, 127, 128]) {
        const { schema, record } = nested(levels);
        for (const mode of ["loose", "strict"] as const) {
          const built = build(schema, { decisionsMode: mode }, true);
          const core = new CoreEvaluator(new runtime.Engine(...built.args), built.callables);
          const asText = core.load(JSON.stringify([record, { a: {} }])).reports();
          expect(core.load([record, { a: {} }]).reports(), `${levels} ${mode}`).toEqual(asText);
          core.free();
        }
        const strict = loadSchema(schema, { decisionsMode: "strict" }).compile([{ id: "r", expr: "a is not missing" }]);
        const accepted = (): boolean => strict.evalOne(record).matched.length === 1;
        if (levels < 127) expect(accepted()).toBe(true);
        else expect(() => accepted()).toThrow("record_validation");
      }
    });

    it("reads the rules a constructed rule set holds when it evaluates, not when it first did", () => {
      const list: FunctionRule[] = [];
      const rules = new CompiledRules(loadSchema("x: Int"), list, {});
      expect(rules.evalOne({ x: 1 }).matched).toEqual([]);
      list.push({ id: "f", fn: (record) => record["x"] === 1 });
      expect(rules.evalOne({ x: 1 }).matched).toEqual(["f"]);
      expect(rules.outcomes([{ x: 1 }])).toEqual([{ f: { kind: "value", value: true } }]);
    });

    it("keeps integers exact at the edges of the Int range", () => {
      const max = 2n ** 63n - 1n;
      expect(matches(`score = ${max}`, [{ name: "a", score: max }])).toEqual([true]);
      expect(matches("score = -9223372036854775808", [{ name: "a", score: -(2n ** 63n) }])).toEqual([true]);
      expect(warnings({ name: "a", score: 2n ** 63n })).toEqual([expect.stringContaining("'score'")]);
      expect(matches("ratio > 9200000000000000000.0", [{ name: "a", ratio: 2n ** 63n }])).toEqual([true]);
      expect(matches("ratio = 0.0", [{ name: "a", ratio: -0 }])).toEqual([true]);
      expect(warnings({ name: "a", ratio: Number.NaN })).toEqual([expect.stringContaining("'ratio'")]);
      expect(warnings({ name: "a", score: 1.5 })).toEqual([expect.stringContaining("'score'")]);
      expect(matches("score = 3", [{ name: "a", score: 3.0 }])).toEqual([true]);
    });
  });
}
