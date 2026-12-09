import { describe, expect, it } from "vitest";

import { AminoError, type Binary, loadSchema, parseSchema } from "../src/full-node.js";

function code(fn: () => unknown): string {
  try {
    fn();
  } catch (e) {
    if (e instanceof AminoError) return e.code;
    throw e;
  }
  return "";
}

const SCHEMA = `# comment
struct Address { street: Str, city: Str }
struct Customer {
    id: Str
    billing: Address
    shipping: Address?
}
amount: Int {min: 0, max: 100}
tags: List[Str|Int]
email: Str?
customer: Customer
score: (a: Int, b: Float?) -> Float
`;

describe("schema", () => {
  it("parses, indexes, and exports", () => {
    const engine = loadSchema(SCHEMA);
    const s = engine.schema;
    expect(s.structs).toHaveLength(2);
    expect(s.fields).toHaveLength(4);
    expect(s.functions).toHaveLength(1);
    expect(s.lookup("customer.billing.city")?.typeName).toBe("Str");
    expect(s.lookup("tags")?.elementTypes).toEqual(["Str", "Int"]);
    expect(s.lookup("tags")?.typeName).toBe("List[Str|Int]");
    expect(s.lookup("amount")?.constraints).toEqual({ min: 0, max: 100 });
    expect(s.lookupFunction("score")).toEqual({
      name: "score",
      params: [
        { name: "a", typeName: "Int", optional: false },
        { name: "b", typeName: "Float", optional: true },
      ],
      returnType: "Float",
      returnOptional: false,
    });
    expect(engine.exportSchema()).toBe(
      [
        "struct Address { street: Str, city: Str }",
        "struct Customer { id: Str, billing: Address, shipping: Address? }",
        "amount: Int {min: 0, max: 100}",
        "tags: List[Str|Int]",
        "email: Str?",
        "customer: Customer",
        "score: (a: Int, b: Float?) -> Float",
      ].join("\n"),
    );
    expect(loadSchema(engine.exportSchema()).exportSchema()).toBe(engine.exportSchema());
  });

  it("exports float constraints as float literals", () => {
    const text = "r: Float {min: 0.000001, max: 1000000000000000000000.0}\nf: Float {oneOf: [1.0, 2.5]}";
    const exported = loadSchema(text).exportSchema();
    expect(exported).toBe("r: Float {min: 0.000001, max: 1000000000000000000000.0}\nf: Float {oneOf: [1.0, 2.5]}");
    expect(parseSchema(text).lookup("f")?.constraints).toEqual({ oneOf: [1, 2.5] });
  });

  it("rejects bad schemas", () => {
    for (const src of ["a: Nope", "a: Int\na: Str", "struct A { b: B }\nstruct B { a: A }", "struct S { x: Int, x: Str }", "a Int", "struct: Int"]) {
      const c = code(() => loadSchema(src));
      expect(["schema_parse", "schema_validation"], src).toContain(c);
    }
  });

  it("parseSchema parses without validating", () => {
    expect(parseSchema("a: Nope").fields[0]?.typeName).toBe("Nope");
    expect(code(() => parseSchema("a Int"))).toBe("schema_parse");
  });
});

describe("parsing", () => {
  it("returns a typed tree", () => {
    const engine = loadSchema("score: Int?\nname: Str\nf: (x: Int) -> Int");
    const expr = engine.parse("f(score) > 3 and name in ['a', 'b'] and score is not missing");
    expect(expr.type).toBe("Bool");
    const root = expr.root as Binary;
    expect(root.op).toBe("and");
    expect(root.def.custom).toBe(false);
    expect(root.right).toMatchObject({ node: "presence", negated: true, operand: { node: "variable", name: "score" } });
    expect((root.left as Binary).right).toMatchObject({ node: "binary", op: "in", right: { value: ["a", "b"], type: "List[Str|Str]" } });
    expect(expr.baseType("email")).toBe("Str");
  });

  it("reports errors with codes and offsets", () => {
    const engine = loadSchema("a: Int\nname: Str");
    for (const [text, c] of [
      ["a >", "syntax"],
      ["missing > 1", "unknown_field"],
      ["name = 5", "type_mismatch"],
      ["nope(a)", "unknown_function"],
    ]) {
      expect(code(() => engine.parse(text as string)), text).toBe(c);
    }
    const r = engine.validate("a >");
    expect(r.ok).toBe(false);
    if (!r.ok) {
      expect(r.error.code).toBe("syntax");
      expect(r.error.offset).toBe(3);
      expect(r.error.message).toBe(`syntax: ${r.error.detail}`);
    }
    expect(engine.validate("a > 1")).toEqual({ ok: true, type: "Bool" });
  });

  it("keeps big integer literals exact", () => {
    const engine = loadSchema("n: Int");
    const root = engine.parse("n = 9007199254740993").root as Binary;
    expect(root.right).toMatchObject({ value: 9007199254740993n });
  });
});

describe("evaluation", () => {
  const engine = loadSchema("amount: Int\nstate: Str");
  const rules = [
    { id: "1", expr: "amount > 0 and state = 'CA'", meta: { ordering: 3 } },
    { id: "2", expr: "amount > 10 and state = 'CA'", meta: { ordering: 2 } },
    { id: "3", expr: "amount >= 100", meta: { ordering: 1 } },
  ];
  const rec = { id: 45, amount: 100, state: "CA" };

  it("all", () => {
    const r = engine.eval(rules, rec);
    expect(r.matched).toEqual(["1", "2", "3"]);
    expect(r.id).toBe(45);
  });
  it("first by ordering", () => {
    expect(engine.eval(rules, rec, { mode: "first", key: "ordering", order: "asc" }).matched).toEqual(["3"]);
    expect(engine.eval(rules, rec, { mode: "first", key: "ordering", order: "desc" }).matched).toEqual(["1"]);
  });
  it("inverse", () => {
    expect(engine.eval(rules, { amount: 5, state: "NY" }, { mode: "inverse" }).excluded).toEqual(["1", "2", "3"]);
  });
  it("score adds numeric rules but matches only true ones", () => {
    const r = engine.eval([{ id: "a", expr: "amount" }, { id: "b", expr: "amount > 0" }], rec, { mode: "score", threshold: 50 });
    expect(r.score).toBe(101);
    expect(r.matched).toEqual(["b"]);
  });
  it("a rule that is not Bool cannot match", () => {
    expect(code(() => engine.compile([{ id: "a", expr: "amount" }]))).toBe("type_mismatch");
  });
  it("missing values are unknown", () => {
    const e = loadSchema("a: Int\nb: Int?");
    const compiled = e.compile([
      { id: "r", expr: "not b = 1" },
      { id: "s", expr: "b = 1 or a = 1" },
      { id: "t", expr: "b is missing" },
    ]);
    expect(compiled.evalOne({ a: 1 }).matched).toEqual(["s", "t"]);
    expect(compiled.outcomes([{ a: 1 }])[0]).toEqual({
      r: { kind: "unknown" },
      s: { kind: "value", value: true },
      t: { kind: "value", value: true },
    });
  });
  it("duplicate rule ids are refused", () => {
    expect(code(() => engine.compile([rules[0] as never, rules[0] as never]))).toBe("config");
  });
});

describe("record validation", () => {
  it("strict mode throws record_validation with the failing field", () => {
    const strict = loadSchema("n: Int {min: 0}\ncontact: email\nstruct P { x: Int }\np: P?", { decisionsMode: "strict" });
    const rule = [{ id: "r", expr: "n > 1" }];
    for (const [record, field] of [
      [{ n: "x", contact: "a@b.co" }, "n"],
      [{ n: -1, contact: "a@b.co" }, "n"],
      [{ n: 2, contact: "nope" }, "contact"],
      [{ n: 2, contact: "a@b.co", p: { x: "1" } }, "p.x"],
    ] as const) {
      try {
        strict.eval(rule, record);
        throw new Error("expected a record_validation error");
      } catch (e) {
        expect(e).toBeInstanceOf(AminoError);
        expect((e as AminoError).code).toBe("record_validation");
        expect((e as AminoError).field).toBe(field);
      }
    }
  });
  it("loose mode makes the field missing with a warning and a diagnostic", () => {
    const loose = loadSchema("n: Int\ncontact: email");
    const r = loose.eval([{ id: "r", expr: "contact is missing" }], { n: 2, contact: "nope" });
    expect(r.matched).toEqual(["r"]);
    expect(r.warnings).toHaveLength(1);
    expect(r.diagnostics).toEqual([{ code: "record_validation", field: "contact", message: r.warnings[0] }]);
  });
  it("undeclared values of any kind are ignored", () => {
    const cyclic: Record<string, unknown> = {};
    cyclic["self"] = cyclic;
    const e = loadSchema("x: Int", { decisionsMode: "strict" });
    const id = Symbol("id");
    const r = e.eval([{ id: "r", expr: "x = 1" }], { x: 1, id, loop: cyclic, f: () => 1, big: 10n ** 30n });
    expect(r.matched).toEqual(["r"]);
    expect(r.id).toBe(id);
  });
  it("a declared value with no JSON form does not conform", () => {
    const cyclic: unknown[] = [];
    cyclic.push(cyclic);
    const e = loadSchema("x: List[Int]?");
    const r = e.eval([{ id: "r", expr: "x is missing" }], { x: cyclic });
    expect(r.matched).toEqual(["r"]);
    expect(r.diagnostics?.map((d) => d.field)).toEqual(["x"]);
  });
  it("big integers keep their exact values", () => {
    const e = loadSchema("n: Int");
    expect(e.eval([{ id: "r", expr: "n = 1152921504606846976" }], { n: 2 ** 60 }).matched).toEqual(["r"]);
    expect(e.eval([{ id: "r", expr: "n = 9007199254740993" }], { n: 9007199254740993n }).matched).toEqual(["r"]);
  });
});

describe("extensibility", () => {
  it("functions and custom operators", () => {
    const engine = loadSchema("text: Str\ntoxicity: (t: Str) -> Float\na: Int\nb: Int", {
      functions: { toxicity: () => 0.9 },
      customOperators: [
        {
          keyword: "near",
          bindingPower: 40,
          inputTypes: ["Int", "Int"],
          returnType: "Bool",
          fn: (x, y) => Math.abs((x as number) - (y as number)) < 5,
        },
      ],
    });
    const r = engine.eval([{ id: "t", expr: "toxicity(text) > 0.5" }, { id: "n", expr: "a near b" }], { text: "hi", a: 3, b: 6 });
    expect(r.matched).toEqual(["t", "n"]);
    expect(code(() => engine.parse("toxicity(a) > 0.5"))).toBe("type_mismatch");
    expect(code(() => engine.parse("toxicity()"))).toBe("type_mismatch");
    expect(code(() => engine.parse("a near b near a"))).toBe("syntax");
    expect((engine.parse("a near b").root as Binary).def).toMatchObject({ custom: true, associativity: "none" });
  });
  it("custom types and their validators", () => {
    const engine = loadSchema("code: zipcode", {
      types: [{ name: "zipcode", base: "Str", validator: (v) => typeof v === "string" && v.length === 5 }],
      decisionsMode: "strict",
    });
    expect(engine.eval([{ id: "r", expr: "code = '12345'" }], { code: "12345" }).matched).toEqual(["r"]);
    expect(code(() => engine.eval([{ id: "r", expr: "code = '1'" }], { code: "1" }))).toBe("record_validation");
    expect(code(() => loadSchema("e: email", { types: [{ name: "email", base: "Str", validator: () => true }] }))).toBe("config");
  });
  it("a function that throws is an evaluation error", () => {
    const engine = loadSchema("x: Int\nboom: (x: Int) -> Bool", {
      functions: {
        boom: () => {
          throw new RangeError("no");
        },
      },
    });
    const compiled = engine.compile([{ id: "r", expr: "boom(x)" }]);
    expect(compiled.evalOne({ x: 1 }).matched).toEqual([]);
    expect(compiled.outcomes([{ x: 1 }])[0]?.["r"]).toEqual({ kind: "error", code: "evaluation", message: "boom failed: RangeError: no" });
  });
  it("limits", () => {
    const engine = loadSchema("a: Int", { maxDepth: 3, maxLength: 20 });
    expect(code(() => engine.parse("((((a > 1))))"))).toBe("depth_exceeded");
    expect(code(() => engine.parse("(((a > 1)))"))).toBe("");
    expect(code(() => engine.parse("a > 1 and a > 1 and a > 1"))).toBe("length_exceeded");
    expect(code(() => loadSchema("a: Int", { maxDepth: 251 }))).toBe("config");
  });
  it("operator registration errors", () => {
    expect(code(() => loadSchema("a: Int", { customOperators: [{ symbol: "=", bindingPower: 45, inputTypes: ["Int", "Int"] }] }))).toBe(
      "operator_conflict",
    );
    expect(code(() => loadSchema("a: Int", { customOperators: [{ symbol: "~", bindingPower: 45 }] }))).toBe("config");
    expect(code(() => loadSchema("a: Int", { operators: ["=", "bogus"] }))).toBe("config");
    expect(code(() => loadSchema("a: Int", { decisionsMode: "lax" as "loose" }))).toBe("config");
  });
});
