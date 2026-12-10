/** The web entry points load their module with fetch and top-level await, and every entry point exports its API. */
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { afterAll, beforeAll, describe, expect, it } from "vitest";

const fetched: string[] = [];
const original = globalThis.fetch;

beforeAll(() => {
  globalThis.fetch = (async (input: string | URL | Request) => {
    const url = input instanceof Request ? input.url : String(input);
    fetched.push(url);
    return new Response(readFileSync(fileURLToPath(url)), { headers: { "content-type": "application/wasm" } });
  }) as typeof fetch;
});

afterAll(() => {
  globalThis.fetch = original;
});

describe("web entry points", () => {
  it("evaluate after loading the full and browser builds", async () => {
    for (const entry of [await import("../src/full-web.js"), await import("../src/browser-web.js")]) {
      const engine = entry.loadSchema("x: Int\nf: (x: Int) -> Bool", { functions: { f: (x) => (x as number) > 1 } });
      expect(engine.eval([{ id: "r", expr: "f(x)" }], { x: 2 }).matched).toEqual(["r"]);
      expect(entry.languageVersion()).toBe("0.2");
    }
    expect(fetched.some((u) => u.endsWith("/wasm/full/amino_full_bg.wasm"))).toBe(true);
    expect(fetched.some((u) => u.endsWith("/wasm/browser/amino_browser_bg.wasm"))).toBe(true);
  });

  it("validate after loading the validator build", async () => {
    const validator = await import("../src/validator-web.js");
    const engine = validator.loadSchema("x: Int", {
      customOperators: [{ keyword: "near", bindingPower: 40, inputTypes: ["Int", "Int"] }],
    });
    expect(engine.validate("x near 1")).toEqual({ ok: true, type: "Bool" });
    expect(engine.check("x")).toBe("Int");
    const bad = engine.validate("x near 'a'");
    expect(bad.ok === false && bad.error.code).toBe("type_mismatch");
    expect(fetched.some((u) => u.endsWith("/wasm/validator/amino_validator_bg.wasm"))).toBe(true);
  });
});
