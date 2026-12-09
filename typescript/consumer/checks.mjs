/**
 * The checks every consumer run makes against one entry point: validation, and for the evaluating entry points,
 * evaluation with callbacks and the record encoding rules that must not depend on the runtime.
 */
export function check(name, entry, evaluates) {
  const fail = (what) => {
    throw new Error(`${name}: ${what}`);
  };
  const v = entry.loadSchema("x: Int", { customOperators: [{ keyword: "near", bindingPower: 40, inputTypes: ["Int", "Int"] }] });
  if (!v.validate("x near 1").ok) fail("validate");
  const bad = v.validate("x near 'a'");
  if (bad.ok || bad.error.code !== "type_mismatch") fail("type_mismatch");
  if (entry.languageVersion() !== "0.2") fail("languageVersion");
  let threw = "";
  try {
    entry.loadSchema("v: Int", { operators: ["standard"] });
  } catch (e) {
    threw = e.code;
  }
  if (threw !== "config") fail("explicit preset list");
  if (!evaluates) return;
  const engine = entry.loadSchema("x: Int\nd: Str?\nf: (n: Int) -> Bool", {
    functions: { f: (n) => n > 0 },
    decisionsMode: "strict",
  });
  const rules = engine.compile([
    { id: "f", expr: "f(x)" },
    { id: "d", expr: "d is missing" },
  ]);
  const own = { x: 1, toJSON: () => ({ x: -1 }), junk: [, 1], id: Symbol("id") };
  if (rules.evalOne(own).matched.join() !== "f,d") fail("own fields and holes");
  const code = (record) => {
    try {
      rules.evalOne(record);
    } catch (e) {
      return e.code;
    }
    return "";
  };
  if (code({ x: 1, d: new Date(0) }) !== "record_validation") fail("a Date is not a string");
  if (code({ x: 1, d: Symbol("d") }) !== "record_validation") fail("a symbol is present and does not conform");
  const big = entry.loadSchema("n: Int");
  if (big.eval([{ id: "r", expr: "n = 1152921504606846976" }], { n: 2 ** 60 }).matched[0] !== "r") fail("exact numbers");

  const legacy = new entry.CompiledRules(
    entry.loadSchema("x: Int", { decisionsMode: "loose" }),
    [{ id: "r", fn: (record) => record.x === 1, meta: {} }, { id: "s", fn: () => false, meta: {} }],
    {},
  );
  if (legacy.evalOne({ x: 1 }).matched.join() !== "r") fail("CompiledRules with rules written as functions");

  const schema = entry.parseSchema("x: Int {oneOf: [1, 2]}");
  schema.fields[0].constraints.oneOf.pop();
  schema.validate(new Set());
  if (schema.export() !== "x: Int {oneOf: [1]}") fail(`export after editing oneOf in place: ${schema.export()}`);
  const reloaded = entry.loadSchema(schema.export());
  if (reloaded.eval([{ id: "r", expr: "x = 2" }], { x: 2 }).matched.length !== 0) fail("a removed oneOf value came back");

  const floats = entry.parseSchema("x: Float {oneOf: [1000000000000000128.0, 2.0]}\ny: Float {oneOf: [100000000000000000000.0, 2.0]}");
  for (const f of floats.fields) f.constraints.oneOf.pop();
  floats.validate(new Set());
  const floatsText = floats.export();
  if (floatsText !== "x: Float {oneOf: [1000000000000000100.0]}\ny: Float {oneOf: [100000000000000000000.0]}") {
    fail(`export after editing a Float oneOf: ${floatsText}`);
  }
  const kept = entry.loadSchema(floatsText, { decisionsMode: "strict" });
  if (kept.eval([{ id: "r", expr: "x > 0.0 and y > 0.0" }], { x: 1000000000000000128n, y: 1e20 }).matched.join() !== "r") {
    fail("a Float oneOf value an edit kept no longer conforms");
  }

  let xReads = 0;
  const accessor = {
    get x() {
      xReads++;
      return xReads === 1 ? 1 : "not an Int";
    },
  };
  const checked = new entry.CompiledRules(
    entry.loadSchema("x: Int", { decisionsMode: "strict" }),
    [
      { id: "string", fn: (record) => typeof record.x === "string" },
      { id: "validated", fn: (record) => record.x === 1 },
    ],
    {},
  );
  if (checked.evalOne(accessor).matched.join() !== "validated" || xReads !== 1) {
    fail("a function rule read a value strict validation never checked");
  }

  const unprintable = {
    toString() {
      throw new Error("no text");
    },
  };
  const throwing = entry.loadSchema("x: Int\ng: (n: Int) -> Int", {
    functions: {
      g: (n) => {
        if (n === 1) throw unprintable;
        return n;
      },
    },
  });
  const thrown = throwing.compile([{ id: "r", expr: "g(x) = 2" }]);
  if (thrown.outcomes([{ x: 1 }])[0].r.kind !== "error") fail("a callback that throws something with no text form");
  if (thrown.evalOne({ x: 2 }).matched.join() !== "r") fail("the engine stopped working after a callback threw");
}
