/** The public API, over a loaded WebAssembly build. Each entry point binds it to its build. */
import { buildTree, type Node } from "./ast.js";
import { CoreEvaluator, type CoreOutcome, type CoreRecords, CoreValidator, type CoreRule } from "./core.js";
import { AminoError, describeThrown, ILL_FORMED, toError, wellFormed } from "./errors.js";
import { build, type Func, type Options, type ResolvedOperator } from "./registration.js";
import type { EvaluatorRuntime, ValidatorRuntime } from "./raw.js";
import type { Read } from "./wire.js";
import { Schema, setCustomBases } from "./schema.js";

/** One expression in a rule set for the in-process target. */
export interface Rule {
  id: string;
  expr: string;
  /** e.g. { ordering: 1 } for first-match mode */
  meta?: Record<string, unknown>;
}

export interface MatchConfig {
  mode?: "all" | "first" | "inverse" | "score";
  /** first: the meta key to order by */
  key?: string;
  /** first: "asc" (default) or "desc" */
  order?: "asc" | "desc";
  /** score: "sum" (the only aggregate) */
  aggregate?: "sum";
  /** score: when set and met, matched lists the rules whose value was true */
  threshold?: number;
}

/** A problem loose record validation found (SPEC.md §8.5): a field it made missing. */
export interface Diagnostic {
  code: "record_validation";
  field: string;
  message: string;
}

export interface MatchResult {
  /** the record's "id" value, if any */
  id: unknown;
  matched: string[];
  excluded: string[];
  score: number | null;
  /** one message per field loose mode made missing */
  warnings: string[];
  /** the same warnings with their code and field path; every result the package returns has it */
  diagnostics?: Diagnostic[];
}

/** An expression's outcome for one record (SPEC.md §9.7): its value, unknown, or an evaluation error. */
export type Outcome = Exclude<CoreOutcome, { kind: "rejected" }>;

const BUILTIN_TYPES = ["ipv4", "ipv6", "cidr", "email", "uuid"];

function construct<R>(runtime: { Engine: new (...args: ReturnType<typeof build>["args"]) => R }, schema: string, options: Options, evaluates: boolean) {
  if (typeof schema !== "string" || !wellFormed(schema)) throw new AminoError("schema_parse", ILL_FORMED);
  const built = build(schema, options, evaluates);
  try {
    return { raw: new runtime.Engine(...built.args), built };
  } catch (e) {
    throw toError(e);
  }
}

/** Reduces custom type names to their primitives: a map from name to base, or an object with a `base` method. */
export type BaseTypes = ReadonlyMap<string, string> | { base(name: string): string };

/** A parsed, type-checked expression ready for any target. */
export class Expression {
  constructor(
    readonly root: Node,
    readonly schema: Schema,
    private readonly bases: BaseTypes = new Map(),
  ) {}

  /** The root's type: "Bool" for a predicate. */
  get type(): string {
    return this.root.type;
  }

  /** Reduces a type name to its primitive: "email" -> "Str". Other names return themselves. */
  baseType(name: string): string {
    return "base" in this.bases ? this.bases.base(name) : (this.bases.get(name) ?? name);
  }
}

const cores = new WeakMap<object, CoreEvaluator>();
const engineFunctions = new WeakMap<CoreEvaluator, Readonly<Record<string, Func>>>();
const engineSchemas = new WeakMap<CoreEvaluator, () => Schema>();

/**
 * Holds a validated schema plus the registered types, operators, and functions an expression may use. Built once,
 * immutable after.
 */
export class EvaluatingEngine {
  private readonly core: CoreEvaluator;
  private readonly runtime: EvaluatorRuntime;
  private readonly text: string;
  private parsed: Schema | undefined;
  private pristine: Schema | undefined;
  private readonly operators: ResolvedOperator[];
  private readonly bases: Map<string, string>;

  /** @internal */
  constructor(runtime: EvaluatorRuntime, schemaText: string, options: Options = {}) {
    const { raw, built } = construct(runtime, schemaText, options, true);
    this.core = new CoreEvaluator(raw, built.callables);
    cores.set(this, this.core);
    engineFunctions.set(this.core, { ...(options.functions ?? {}) });
    engineSchemas.set(this.core, () => this.declarations());
    this.operators = built.operators;
    this.bases = new Map([
      ...BUILTIN_TYPES.map((n): [string, string] => [n, "Str"]),
      ...(options.types ?? []).map((t): [string, string] => [t.name, t.base]),
    ]);
    this.runtime = runtime;
    this.text = schemaText;
  }

  /** The schema's declarations. Changing them changes neither the engine nor `exportSchema()`. */
  get schema(): Schema {
    this.parsed ??= this.parseDeclarations();
    return this.parsed;
  }

  /** The engine's own copy of its declarations, which no caller can change. */
  private declarations(): Schema {
    this.pristine ??= this.parseDeclarations();
    return this.pristine;
  }

  private parseDeclarations(): Schema {
    return setCustomBases(new Schema(this.runtime.parseSchema(this.text)), (name) => this.bases.get(name));
  }

  /** The engine's schema as .amn text (SPEC.md §5.10). */
  exportSchema(): string {
    return this.core.export();
  }

  /** Parses and type-checks one expression. Throws AminoError. */
  parse(text: string): Expression {
    const { listing } = this.core.tree(text);
    return new Expression(buildTree(listing, this.operators), this.schema, this.bases);
  }

  /**
   * Validates without throwing: the way a browser composer checks input as the user types. Returns the expression's
   * type on success or the error.
   */
  validate(text: string): { ok: true; type: string } | { ok: false; error: AminoError } {
    const v = this.core.validate(text);
    return v.ok ? v : { ok: false, error: new AminoError(v.code, v.message, undefined, v.offset) };
  }

  /**
   * Parses every rule and returns a reusable rule set. Only a `Bool` rule can match (SPEC.md §9.8), so a rule of
   * another type throws `type_mismatch`, except in `score` mode, where an `Int` or `Float` rule adds its value.
   */
  compile(rules: Rule[], match: MatchConfig = {}): CompiledRules {
    const seen = new Set<string>();
    const compiled: CompiledExpression[] = [];
    const score = (match.mode ?? "all") === "score";
    try {
      for (const r of rules) {
        if (seen.has(r.id)) throw new AminoError("config", `duplicate rule id "${r.id}"`);
        seen.add(r.id);
        const rule = this.core.compile(r.expr);
        compiled.push({ id: r.id, rule, meta: r.meta ?? {} });
        const numeric = rule.type === "Int" || rule.type === "Float" || ["Int", "Float"].includes(this.bases.get(rule.type) ?? "");
        if (rule.type !== "Bool" && !(score && numeric)) {
          throw new AminoError("type_mismatch", `rule "${r.id}" has type ${rule.type}, and a rule here must be ${score ? "Bool, Int, or Float" : "Bool"}`);
        }
      }
    } catch (e) {
      for (const c of compiled) c.rule.free();
      throw e;
    }
    return new CompiledRules(this.core, compiled, match);
  }

  /** Compiles and evaluates in one call. */
  eval(rules: Rule[], decision: Record<string, unknown>, match: MatchConfig = {}): MatchResult {
    const compiled = this.compile(rules, match);
    try {
      return compiled.evalOne(decision);
    } finally {
      compiled.free();
    }
  }

  /**
   * Releases the engine's WebAssembly memory now, instead of when it is garbage collected. Freeing twice does nothing.
   * Afterwards the engine and the rules it compiled throw AminoError `config`; free them in any order.
   */
  free(): void {
    this.core.free();
  }
}

/** One compiled rule of a rule set, as `Engine.compile` makes it. */
export interface CompiledExpression {
  id: string;
  rule: CoreRule;
  meta: Record<string, unknown>;
}

/**
 * A rule written as a function, as the old package's `CompiledRules` constructor took it. `fn` gets the record as the
 * core validated it, and the engine's functions. The record's declared fields are frozen copies of the values the core
 * read, each read once; loose mode leaves out the fields it made missing, and undeclared fields are passed as they
 * are. Its value is used like an expression's: it matches when it is `true`; `null` or `undefined` is unknown, and a
 * throw or a value of another kind is an evaluation error.
 */
export interface FunctionRule {
  id: string;
  fn: (record: Record<string, unknown>, functions: Record<string, Func>) => unknown;
  meta?: Record<string, unknown>;
}

export type CompiledRule = CompiledExpression | FunctionRule;

interface Loaded {
  records: CoreRecords;
  missing: string[][];
  ids: unknown[];
  views: Record<string, unknown>[] | undefined;
}

/**
 * The record a function rule gets: the declared fields as the core validated them, read once and frozen, and the
 * undeclared fields of the decision, which the core ignores, without the paths loose mode made missing.
 */
function view(
  decision: Record<string, unknown>,
  id: unknown,
  fields: Record<string, unknown>,
  declared: ReadonlySet<string> | undefined,
  missing: readonly string[],
  schema: Schema | undefined,
): Record<string, unknown> {
  const entries: [string, unknown][] = [];
  if (declared !== undefined) {
    const keys = decision !== null && typeof decision === "object" ? Object.keys(decision) : [];
    for (const k of keys) if (!declared.has(k)) entries.push([k, k === "id" ? id : decision[k]]);
  }
  const record = cleaned(Object.fromEntries([...entries, ...Object.entries(fields)]), missing, schema);
  for (const k of Object.keys(record)) if (declared === undefined || declared.has(k)) deepFreeze(record[k]);
  return Object.freeze(record);
}

/** Freezes the plain objects and arrays a record's validated fields were copied into, so no rule can change them. */
function deepFreeze(value: unknown): void {
  if (value === null || typeof value !== "object" || Object.isFrozen(value)) return;
  Object.freeze(value);
  for (const v of Object.values(value)) deepFreeze(v);
}

/** An object's own property, never one it inherits, so a key such as `__proto__` reads the record's own value. */
function own(object: Record<string, unknown>, key: string): unknown {
  return Object.hasOwn(object, key) ? object[key] : undefined;
}

/** A record without the field paths loose mode made missing, and without declared top-level fields that are null. */
function cleaned(record: Record<string, unknown>, missing: readonly string[], schema: Schema | undefined): Record<string, unknown> {
  const out: Record<string, unknown> = { ...record };
  for (const f of schema?.fields ?? []) {
    if (own(out, f.name) === null || own(out, f.name) === undefined) delete out[f.name];
  }
  for (const path of missing) {
    const parts = path.split(".");
    let holder: Record<string, unknown> | undefined = out;
    for (const part of parts.slice(0, -1)) {
      const next: unknown = holder === undefined ? undefined : own(holder, part);
      if (holder === undefined || next === null || typeof next !== "object" || Array.isArray(next)) {
        holder = undefined;
        break;
      }
      const copy: Record<string, unknown> = { ...(next as Record<string, unknown>) };
      Object.defineProperty(holder, part, { value: copy, writable: true, enumerable: true, configurable: true });
      holder = copy;
    }
    if (holder !== undefined) delete holder[parts[parts.length - 1] as string];
  }
  return out;
}

function functionOutcome(rule: FunctionRule, record: Record<string, unknown>, functions: Record<string, Func>): Outcome {
  let value: unknown;
  try {
    value = rule.fn(record, functions);
  } catch (e) {
    return { kind: "error", code: "evaluation", message: describeThrown(e) };
  }
  if (value === null || value === undefined) return { kind: "unknown" };
  if (typeof value === "boolean" || typeof value === "number" || typeof value === "bigint" || typeof value === "string") {
    return { kind: "value", value };
  }
  return { kind: "error", code: "evaluation", message: `rule "${rule.id}" returned a ${typeof value}` };
}

/** A rule's value for one record, as `CompiledRules.match` combines them. */
interface RuleValue {
  id: string;
  value: unknown;
  meta: Record<string, unknown>;
}

const NO_META: Record<string, unknown> = Object.freeze({});

const isTrue = (r: { value: unknown }): boolean => r.value === true;

function warning(path: string): string {
  return `Field '${path}' is missing or does not conform to the schema, so it is treated as missing`;
}

/** A rule set compiled once for repeated evaluation. Immutable; to change rules, compile again. */
export class CompiledRules {
  private readonly core: CoreEvaluator;

  private released = false;
  private declared: ReadonlySet<string> | undefined;
  private functionRules: boolean | undefined;

  /**
   * Get one from `Engine.compile`. Constructed directly, as the old package allowed, it takes rules written as
   * functions (`FunctionRule`), or none, and validates records with the engine.
   */
  constructor(
    engine: EvaluatingEngine | CoreEvaluator,
    private readonly rules: CompiledRule[] = [],
    private readonly cfg: MatchConfig = {},
  ) {
    const core = engine instanceof CoreEvaluator ? engine : cores.get(engine);
    if (core === undefined) throw new AminoError("config", "CompiledRules needs an engine from this package");
    for (const r of rules) {
      if (!("rule" in r) && typeof (r as FunctionRule).fn !== "function") {
        throw new AminoError("config", `rule "${String((r as { id?: unknown }).id)}" needs a compiled rule or a fn`);
      }
    }
    this.core = core;
  }

  /** Each rule's outcomes for loaded records, in rule order. */
  private outcomesOf(loaded: Loaded): Outcome[][] {
    const functions = engineFunctions.get(this.core) ?? {};
    return this.rules.map((r) => {
      if ("rule" in r) return r.rule.outcomes(loaded.records) as Outcome[];
      return (loaded.views ?? []).map((record) => functionOutcome(r, record, { ...functions }));
    });
  }

  /**
   * Validates the decisions once. Each property is read once, so function rules see the values the core validated.
   * Returns the loaded records, the field paths loose mode made missing in each, each decision's `id`, and, when
   * there are function rules, the record each of them gets.
   */
  private load(decisions: readonly Record<string, unknown>[]): Loaded {
    if (this.released) throw new AminoError("config", "the rule set was freed");
    this.functionRules ??= this.rules.some((r) => !("rule" in r));
    const functionRules = this.functionRules;
    const read: Read = functionRules ? { fields: [], ids: [] } : { ids: [] };
    const records = this.core.load(decisions, read);
    const missing: string[][] = [];
    for (let i = 0; i < decisions.length; i++) missing.push([]);
    try {
      for (const [i, r] of records.issues()) {
        if (!r.ok) throw new AminoError("record_validation", r.message, r.paths[0]);
        missing[i] = r.warnings;
      }
      let views: Record<string, unknown>[] | undefined;
      if (functionRules) {
        const schema = engineSchemas.get(this.core)?.();
        this.declared ??= schema === undefined ? undefined : new Set(schema.fields.map((f) => f.name));
        const declared = this.declared;
        views = decisions.map((d, i) => view(d, read.ids[i], read.fields?.[i] ?? {}, declared, missing[i] ?? [], schema));
      }
      return { records, missing, ids: read.ids, views };
    } catch (e) {
      records.free();
      throw e;
    }
  }

  /** Evaluates against one record. Throws only for a strict-mode validation failure. */
  evalOne(decision: Record<string, unknown>): MatchResult {
    return this.eval([decision])[0] as MatchResult;
  }

  eval(decisions: Record<string, unknown>[]): MatchResult[] {
    const loaded = this.load(decisions);
    const { records, missing } = loaded;
    try {
      if ((this.cfg.mode ?? "all") === "all" && loaded.views === undefined) {
        const flags = this.rules.map((r) => (r as CompiledExpression).rule.filter(records));
        const out: MatchResult[] = [];
        for (let i = 0; i < decisions.length; i++) {
          const result = this.result(loaded.ids[i], missing[i] ?? []);
          for (let k = 0; k < flags.length; k++) {
            if (flags[k]?.[i] === true) result.matched.push((this.rules[k] as CompiledRule).id);
          }
          out.push(result);
        }
        return out;
      }
      const score = (this.cfg.mode ?? "all") === "score";
      const values: unknown[][] =
        score || loaded.views !== undefined
          ? this.outcomesOf(loaded).map((os) => os.map((o) => (o.kind === "value" ? o.value : null)))
          : this.rules.map((r) => (r as CompiledExpression).rule.filter(records));
      const out: MatchResult[] = [];
      for (let i = 0; i < decisions.length; i++) {
        const results: RuleValue[] = [];
        for (let k = 0; k < this.rules.length; k++) {
          const r = this.rules[k] as CompiledRule;
          results.push({ id: r.id, value: values[k]?.[i], meta: r.meta ?? NO_META });
        }
        out.push(this.match(loaded.ids[i], results, missing[i] ?? []));
      }
      return out;
    } finally {
      records.free();
    }
  }

  /**
   * Each rule's outcome for each record (SPEC.md §9.7): its value, unknown, or an evaluation error. Returns one
   * object per record, from rule id to outcome. Throws for a record strict mode rejects, as `eval` does.
   */
  outcomes(decisions: Record<string, unknown>[]): Record<string, Outcome>[] {
    const loaded = this.load(decisions);
    try {
      const all = this.outcomesOf(loaded);
      return decisions.map((_, i) => Object.fromEntries(this.rules.map((r, k) => [r.id, all[k]?.[i] as Outcome])));
    } finally {
      loaded.records.free();
    }
  }

  /** Releases the compiled rules' WebAssembly memory now, instead of when they are garbage collected. Freeing twice
   * does nothing. */
  free(): void {
    this.released = true;
    for (const r of this.rules) if ("rule" in r) r.rule.free();
  }

  /** A result that matches no rule, with a warning for each path loose mode made missing. */
  private result(id: unknown, paths: string[]): MatchResult {
    const warnings = paths.length === 0 ? [] : paths.map(warning);
    return {
      id,
      matched: [],
      excluded: [],
      score: null,
      warnings,
      diagnostics:
        paths.length === 0
          ? []
          : paths.map((field, i) => ({ code: "record_validation", field, message: warnings[i] as string })),
    };
  }

  private match(id: unknown, results: RuleValue[], paths: string[]): MatchResult {
    const out = this.result(id, paths);
    const mode = this.cfg.mode ?? "all";
    switch (mode) {
      case "all":
        for (const r of results) if (r.value === true) out.matched.push(r.id);
        break;
      case "first": {
        const matched = results.filter(isTrue);
        if (matched.length === 0) break;
        const key = this.cfg.key;
        if (key !== undefined) {
          const desc = this.cfg.order === "desc";
          const keyOf = (r: { meta: Record<string, unknown> }): number => {
            const v = r.meta[key];
            return typeof v === "number" && !Number.isNaN(v) ? v : Number.POSITIVE_INFINITY;
          };
          matched.sort((a, b) => (desc ? keyOf(b) - keyOf(a) : keyOf(a) - keyOf(b)));
        }
        out.matched = [(matched[0] as { id: string }).id];
        break;
      }
      case "inverse":
        out.excluded = results.filter((r) => !isTrue(r)).map((r) => r.id);
        break;
      case "score": {
        let total = 0;
        for (const r of results) {
          if (typeof r.value === "boolean") total += r.value ? 1 : 0;
          else if (typeof r.value === "number") total += r.value;
          else if (typeof r.value === "bigint") total += Number(r.value);
        }
        out.score = total;
        if (this.cfg.threshold !== undefined && total >= this.cfg.threshold) {
          out.matched = results.filter(isTrue).map((r) => r.id);
        }
        break;
      }
      default:
        throw new AminoError("config", `unknown match mode "${String(mode)}"`);
    }
    return out;
  }
}

/** Validates expressions against a schema, without evaluating them: the validator entry point's engine. */
export class ValidatingEngine {
  private readonly core: CoreValidator;

  /** @internal */
  constructor(runtime: ValidatorRuntime, schemaText: string, options: Options = {}) {
    const { raw, built } = construct(runtime, schemaText, options, false);
    this.core = new CoreValidator(raw, built.callables);
  }

  /**
   * Validates without throwing: the way a browser composer checks input as the user types. Returns the expression's
   * type on success or the error.
   */
  validate(text: string): { ok: true; type: string } | { ok: false; error: AminoError } {
    const v = this.core.validate(text);
    return v.ok ? v : { ok: false, error: new AminoError(v.code, v.message, undefined, v.offset) };
  }

  /** Parses and type-checks one expression and returns its type. Throws AminoError. */
  check(text: string): string {
    const v = this.validate(text);
    if (!v.ok) throw v.error;
    return v.type;
  }

  /** Releases the engine's WebAssembly memory now, instead of when it is garbage collected. */
  free(): void {
    this.core.free();
  }
}

export type { Options };
