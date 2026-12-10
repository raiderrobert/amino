/**
 * Records reach the core in the binary form `src/wire.ts` writes. These cases check what that form has to get right
 * beyond what the corpus covers: batches larger than the writer's buffer, a getter that evaluates while a batch is
 * being written, strings that are not ASCII or not well formed, objects given for struct fields, and integers at the
 * edges of the `Int` range.
 */
import { describe, expect, it } from "vitest";

import { loadSchema as loadBrowser } from "../src/browser-node.js";
import { loadSchema as loadFull } from "../src/full-node.js";

const SCHEMA = "struct Meta { tier: Int, label: Str? }\nname: Str\nscore: Int?\nmeta: Meta?\nratio: Float?";

for (const [entry, loadSchema] of [
  ["full", loadFull],
  ["browser", loadBrowser],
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
