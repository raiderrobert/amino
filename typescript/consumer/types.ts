/**
 * Type-checks code written against the package before it moved onto WebAssembly, against the installed package's
 * declarations.
 */
import {
  AminoError,
  CompiledRules,
  Engine,
  Expression,
  type FunctionDef,
  type MatchConfig,
  type MatchResult,
  type Node,
  type OperatorDef,
  type Options,
  type Rule,
  Schema,
  type TypeDef,
  isAminoError,
  loadSchema,
  parseSchema,
} from "@raiderrobert/amino";
import { loadSchema as loadValidator } from "@raiderrobert/amino/validator";

const op: OperatorDef = { keyword: "near", bindingPower: 40, inputTypes: ["Int", "Int"], fn: (a, b) => a === b };
const type: TypeDef = { name: "sku", base: "Str", validator: (v) => typeof v === "string" };
const options: Options = { customOperators: [op], types: [type], decisionsMode: "loose", maxDepth: 50 };
const engine: Engine = loadSchema("x: Int\ns: sku", options);
const rules: Rule[] = [{ id: "r", expr: "x near 1", meta: { ordering: 1 } }];
const match: MatchConfig = { mode: "first", key: "ordering" };
const compiled: CompiledRules = engine.compile(rules, match);
const result: MatchResult = compiled.evalOne({ x: 1 });
const old: MatchResult = { id: 1, matched: [], excluded: [], score: null, warnings: [] };
const fn: FunctionDef = { name: "f", params: [{ name: "a", typeName: "Int", optional: false }], returnType: "Int" };
const schema: Schema = parseSchema("x: Int");
schema.validate(new Set(["sku"]));
const empty: string = new Schema().export();
const rebuilt = new CompiledRules(engine, [], {});
const legacy = new CompiledRules(engine, [{ id: "r", fn: () => true, meta: {} }], {});
const legacyResult: MatchResult = legacy.evalOne({ x: 1 });
const root: Node = { node: "variable", name: "x", type: "Int" };
const expr = new Expression(root, schema, { base: (n: string) => n });
const parsed: Expression = engine.parse("x = 1");
const checked = engine.validate("x >");
const message: string = checked.ok ? checked.type : checked.error.message;
const validated = loadValidator("x: Int").validate("x = 1");
const isError: boolean = isAminoError(new AminoError("config", "x")) && validated.ok;

export { compiled, empty, expr, fn, isError, legacyResult, message, old, parsed, rebuilt, result };
