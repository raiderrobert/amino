/**
 * Checks what the corpus runner cannot: records built from JavaScript values keep their exact numbers, records stay
 * bound to the engine that loaded them, outcomes cover expressions of any type, validation reports reach the
 * caller, and hostile records raise errors.
 *
 * Usage: node test/native.mjs index|browser
 */
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const entry = process.argv[2] ?? "index";
const pkg = { index: "full", browser: "browser" }[entry];
const { AminoError, Engine, init } = await import(`../dist/${entry}.js`);
await init(readFileSync(join(dirname(fileURLToPath(import.meta.url)), "..", "pkg", pkg, "amino_wasm_bg.wasm")));

const ints = new Engine("n: Int?\nf: Float?");
const big = 2 ** 60;
assert.equal(JSON.stringify(big), "1152921504606847000");
assert.deepEqual(ints.compile("n = 1152921504606846976").filter([{ n: big }]), [true]);
assert.deepEqual(ints.compile("n = 1152921504606847000").filter([{ n: big }]), [false]);
assert.deepEqual(ints.compile("n = 9007199254740993").filter([{ n: 9007199254740993n }]), [true]);
assert.deepEqual(ints.compile("n = 9007199254740993").filter('[{"n": 9007199254740993}]'), [true]);
assert.deepEqual(ints.compile("f = 9007199254740992").filter('[{"f": 9007199254740993}]'), [true]);
assert.deepEqual(ints.compile("f is missing").filter([{ f: Infinity }]), [true]);
assert.deepEqual(ints.validateRecord({ f: Infinity }), { ok: true, warnings: ["f"] });

const value = ints.compile("n").outcomes([{ n: 5 }, {}, { n: 9007199254740993n }]);
assert.deepEqual(value, [
  { kind: "value", value: 5 },
  { kind: "unknown" },
  { kind: "value", value: 9007199254740993n },
]);
assert.throws(() => ints.compile("n").filter([{ n: 5 }]), (e) => e instanceof AminoError && e.code === "type_mismatch");
assert.ok(Object.is(ints.compile("f").outcomes([{ f: -0 }])[0].value, 0));
assert.ok(Object.is(ints.compile("f").outcomes('[{"f": -0.0}, {"f": -1e-400}]')[1].value, 0));
assert.ok(Object.is(ints.compile("-0.0").outcomes([{}])[0].value, 0));

const x = new Engine("x: Int");
const min = new Engine("x: Int {min: 5}");
const loaded = x.load([{ x: 3 }]);
assert.deepEqual(x.compile("x = 3").filter(loaded), [true]);
assert.throws(() => min.compile("x = 3").filter(loaded), (e) => e instanceof AminoError && e.code === "config");
assert.deepEqual(min.load([{ x: 3 }]).reports(), [{ ok: true, warnings: ["x"] }]);

const strict = new Engine("x: Int {min: 5}", { mode: "strict" });
const rejected = strict.load([{ x: 3 }, { x: 7 }]);
assert.equal(rejected.reports()[0].code, "record_validation");
assert.deepEqual(strict.compile("x = 7").outcomes(rejected).map((o) => o.kind), ["rejected", "value"]);
assert.equal(strict.validateRecord({ x: 3 }).code, "record_validation");

const cyclic = { x: 1 };
cyclic.self = cyclic;
assert.throws(() => x.compile("x = 1").filter([cyclic]), (e) => e instanceof AminoError && e.code === "config");
let deep = 1;
for (let i = 0; i < 200; i++) deep = [deep];
assert.throws(() => x.compile("x = 1").filter([{ x: 1, junk: deep }]), (e) => e instanceof AminoError && e.code === "config");

const rawJSON = JSON.rawJSON;
JSON.rawJSON = undefined;
try {
  assert.deepEqual(ints.compile("n = 1152921504606846976").filter([{ n: big }]), [true]);
  assert.deepEqual(ints.compile("n = 9007199254740993").filter([{ n: 9007199254740993n }]), [true]);
  assert.ok(Object.is(ints.compile("f").outcomes([{ f: -0 }])[0].value, 0));
  assert.deepEqual(ints.validateRecord({ f: -Infinity }), { ok: true, warnings: ["f"] });
  assert.throws(() => x.compile("x = 1").filter([cyclic]), (e) => e instanceof AminoError && e.code === "config");
  assert.throws(() => x.compile("x = 1").filter([{ x: 1, junk: deep }]), (e) => e instanceof AminoError && e.code === "config");
} finally {
  JSON.rawJSON = rawJSON;
}

const limits = new Engine("a: Bool", { maxDepth: 250, maxLength: 1_000_000 });
const nested = "a or a and not a = (".repeat(125) + "a" + ")".repeat(125);
let chain = "a";
while (chain.length < 999_990) chain += " or a";
for (const text of [nested, chain]) {
  assert.equal(limits.validate(text).type, "Bool");
  assert.equal(limits.compile(text).outcomes([{ a: true }])[0].kind, "value");
}
assert.equal(limits.validate("(".repeat(251) + "a" + ")".repeat(251)).code, "depth_exceeded");
assert.throws(() => new Engine("a: Bool", { maxDepth: 251 }), (e) => e instanceof AminoError && e.code === "config");
for (let i = 0; i < 200; i++) limits.validate("(".repeat(250) + "a" + ")".repeat(250));

if (entry === "browser") {
  const p = new Engine("code: Str? {pattern: '[A-Z]{2}[0-9]+'}");
  assert.deepEqual(p.compile("code is missing").filter([{ code: "AB12" }, { code: "ab12" }]), [false, true]);
}
console.log(`native ${entry}: ok`);
