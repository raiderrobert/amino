# amino for TypeScript

Parse, type-check, and evaluate amino expressions in the browser or in Node. The package runs the Rust core in [`../rust/`](../rust/README.md), the reference implementation, compiled to WebAssembly, so it follows [`../spec/SPEC.md`](../spec/SPEC.md) exactly and passes every case in [`../spec/conformance/`](../spec/conformance/README.md) that applies to it. Upgrading from the pure-TypeScript version? [CHANGELOG.md](CHANGELOG.md) lists every change you can notice and what to do about each.

Not published yet. Install from the repository:

```bash
pnpm add github:raiderrobert/amino#path:typescript
```

Building it from the repository needs the Rust toolchain pinned in `../rust/justfile`, because the WebAssembly modules are built, not committed.

## Three entry points

| Import | Does | gzip, WebAssembly and JavaScript | For |
|---|---|---|---|
| `@raiderrobert/amino` | validates and evaluates; matches `pattern` constraints in linear time with the `regex` crate | 198.2 KB | Node services, and the default |
| `@raiderrobert/amino/validator` | validates only | 43.5 KB | a browser that checks expressions as the user types |
| `@raiderrobert/amino/browser` | validates and evaluates; matches `pattern` constraints with the browser's `RegExp` | 93.6 KB | evaluating in a browser |

**The `browser` entry point must not evaluate untrusted records on a server.** `RegExp` backtracks, so a crafted value can take exponential time against a pattern such as `(a|a)*b`, and the match runs on the caller's thread. In a browser, evaluate records the user did not write in a Web Worker you can terminate ([ADR 008](../docs/adr/008-the-rust-core-is-the-reference-implementation.md)).

In Node each entry point loads its WebAssembly module synchronously, from the file beside it. Elsewhere it loads the module with top-level `await`, from `new URL("…_bg.wasm", import.meta.url)`, before the import finishes, so the API stays synchronous. Vite, webpack 5, esbuild, and browsers' native modules handle that; the `.wasm` file has to be served as an asset.

## Validating in the browser

The first job is feedback while the user types. A search box or a rules editor calls `validate()` on every change and shows the error before anything is sent anywhere. The backend still re-parses; browser validation is a convenience, not a security boundary.

```ts
import { loadSchema } from "@raiderrobert/amino/validator";

const engine = loadSchema(`
credit_score: Int
state_code: Str
income: Int
`);

const result = engine.validate(input.value);
if (!result.ok) {
  showError(result.error.code, result.error.detail, result.error.offset); // "unknown_field", "type_mismatch", ...
}
```

`validate()` never throws. `check()` does the same work, returns the expression's type, and throws an `AminoError` instead. The other entry points have `validate()` too, and `parse()`, which returns the typed tree.

The schema comes from the backend. Fetch `export_schema()` from the Python service, or `exportSchema()` from a Node one, and pass the text to `loadSchema()` so the browser validates against exactly what the server will accept. Register custom types and custom operators with the same signatures as the server; the validator needs no implementations.

## As a full host

```ts
import { loadSchema } from "@raiderrobert/amino";

const engine = loadSchema(schemaText);

// As a rules engine: hold the rules fixed, stream records past them.
const verdict = engine.eval(
  [{ id: "decline", expr: "credit_score < 600 and state_code in ['CA', 'NY']" }],
  { credit_score: 580, state_code: "CA", income: 45000 },
);
verdict.matched; // ["decline"]

// Compile once for many records, with a match mode.
const compiled = engine.compile(rules, { mode: "first", key: "ordering", order: "asc" });
for (const r of compiled.eval(records)) r.matched;

// Each rule's outcome for each record: a value, unknown, or an evaluation error (SPEC.md §9.7).
compiled.outcomes(records); // [{ decline: { kind: "value", value: true } }, ...]
```

Only a `Bool` rule can match a record. A comparison with a missing field is unknown, and unknown never matches; use `x is missing` to ask about the field itself. Match modes (`all`, `first`, `inverse`, `score`) behave as documented in [`../docs/targets.md`](../docs/targets.md#match-modes). There are no SQL targets in this package.

Records keep their exact numbers: an integer outside JavaScript's safe range, a `bigint`, or a `JSON.rawJSON` value reaches the core as the exact integer. Keys the schema does not declare are ignored.

An engine and its compiled rules hold WebAssembly memory, which the garbage collector frees, but slowly. Call `free()` to free it at once, for example when compiling rules per request.

## Configuration

Everything is set at construction and the engine is immutable after:

```ts
const engine = loadSchema(schemaText, {
  functions: { toxicity: (text) => model.score(text as string) },
  types: [{ name: "sku", base: "Str", validator: isSKU }],
  customOperators: [
    { keyword: "near", bindingPower: 40, inputTypes: ["Int", "Int"], returnType: "Bool", fn: (a, b) => ... },
  ],
  operators: "minimal",           // or ["=", "!="]; and/or/not are always on
  decisionsMode: "strict",        // default "loose"
  maxDepth: 100,                  // at most 250 in these builds
  maxLength: 10000,               // octets of UTF-8
});
```

A function gets one argument per declared parameter, `null` for a missing optional one, and a struct as an object with every field. Its result must be a value of the declared result type, or `null` for an optional result; anything else, or a throw, makes the call an evaluation error. A custom operator's `inputTypes` name types as schema text writes them; without `associativity`, an infix operator takes the associativity of the operators already at its binding power. A custom operator's `fn` only matters for evaluation.

## Errors

Every failure is an `AminoError` with a `code` from SPEC.md §11, or `config` for an option the core refuses. `offset` is where in the text the error is, counted in Unicode scalar values, and `field` is the field path a `record_validation` error is about.

| code | meaning |
|---|---|
| `syntax` | not a well-formed expression |
| `unknown_field` | identifier is not in the schema |
| `unknown_function` | call to an undeclared function |
| `unknown_operator` | operator not enabled in this preset |
| `type_mismatch` | operands or arguments of incompatible types, or a rule whose type cannot match |
| `depth_exceeded`, `length_exceeded` | past `maxDepth` or `maxLength` |
| `schema_parse`, `schema_validation` | the schema text is not valid |
| `record_validation` | a record does not conform in strict mode |
| `operator_conflict` | a custom operator SPEC.md §6.5 forbids |
| `config` | an option the core refuses |

## Layout

```
src/            the package: one entry point per build and loader, the public API in engine.ts, and the thin layer
                over the WebAssembly modules in core.ts
test/           vitest; conformance.test.ts runs ../spec/conformance through every entry point
wasm/           the WebAssembly modules and their glue, built by `just build-wasm` in ../rust; not committed
dist/           build output, not committed
```

## Develop

Node 20 or newer, pnpm, and the toolchain `../rust/README.md` lists for `just build-wasm`.

```bash
cd ../rust && just build-wasm        # builds the modules into wasm/ and the package into dist/
cd ../typescript
pnpm typecheck && pnpm test
```

Or `just test-ts` from the repository root.
