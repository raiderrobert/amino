/** The public API, over a loaded WebAssembly build. Each entry point binds it to its build. */
import { buildTree, type Node } from "./ast.js";
import { CoreEvaluator, type CoreOutcome, type CoreRecords, CoreValidator, type CoreRule } from "./core.js";
import { AminoError, ILL_FORMED, toError, wellFormed } from "./errors.js";
import { build, type Options, type ResolvedOperator } from "./registration.js";
import type { EvaluatorRuntime, ValidatorRuntime } from "./raw.js";
import { Schema } from "./schema.js";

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

/**
 * Holds a validated schema plus the registered types, operators, and functions an expression may use. Built once,
 * immutable after.
 */
export class EvaluatingEngine {
  private readonly core: CoreEvaluator;
  private readonly runtime: EvaluatorRuntime;
  private readonly text: string;
  private parsed: Schema | undefined;
  private readonly operators: ResolvedOperator[];
  private readonly bases: Map<string, string>;

  /** @internal */
  constructor(runtime: EvaluatorRuntime, schemaText: string, options: Options = {}) {
    const { raw, built } = construct(runtime, schemaText, options, true);
    this.core = new CoreEvaluator(raw, built.callables);
    cores.set(this, this.core);
    this.operators = built.operators;
    this.bases = new Map([
      ...BUILTIN_TYPES.map((n): [string, string] => [n, "Str"]),
      ...(options.types ?? []).map((t): [string, string] => [t.name, t.base]),
    ]);
    this.runtime = runtime;
    this.text = schemaText;
  }

  /** The schema's declarations. */
  get schema(): Schema {
    this.parsed ??= new Schema(this.runtime.parseSchema(this.text));
    return this.parsed;
  }

  /** The schema as .amn text (SPEC.md §5.10). */
  exportSchema(): string {
    return this.schema.export();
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
    const compiled: CompiledRule[] = [];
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
export interface CompiledRule {
  id: string;
  rule: CoreRule;
  meta: Record<string, unknown>;
}

function warning(path: string): string {
  return `Field '${path}' is missing or does not conform to the schema, so it is treated as missing`;
}

/** A rule set compiled once for repeated evaluation. Immutable; to change rules, compile again. */
export class CompiledRules {
  private readonly core: CoreEvaluator;

  /** Get one from `Engine.compile`. Constructed directly with no rules, it validates records and matches nothing. */
  constructor(
    engine: EvaluatingEngine | CoreEvaluator,
    private readonly rules: CompiledRule[] = [],
    private readonly cfg: MatchConfig = {},
  ) {
    const core = engine instanceof CoreEvaluator ? engine : cores.get(engine);
    if (core === undefined) throw new AminoError("config", "CompiledRules needs an engine from this package");
    this.core = core;
  }

  private load(decisions: readonly Record<string, unknown>[]): { records: CoreRecords; missing: string[][] } {
    const records = this.core.load(decisions);
    const missing: string[][] = [];
    for (const r of records.reports()) {
      if (!r.ok) {
        records.free();
        throw new AminoError("record_validation", r.message, r.paths[0]);
      }
      missing.push(r.warnings);
    }
    return { records, missing };
  }

  /** Evaluates against one record. Throws only for a strict-mode validation failure. */
  evalOne(decision: Record<string, unknown>): MatchResult {
    return this.eval([decision])[0] as MatchResult;
  }

  eval(decisions: Record<string, unknown>[]): MatchResult[] {
    const { records, missing } = this.load(decisions);
    try {
      const values: unknown[][] =
        (this.cfg.mode ?? "all") === "score"
          ? this.rules.map((r) => r.rule.outcomes(records).map((o) => (o.kind === "value" ? o.value : null)))
          : this.rules.map((r) => r.rule.filter(records));
      return decisions.map((d, i) =>
        this.match(
          d["id"],
          this.rules.map((r, k) => ({ id: r.id, value: values[k]?.[i], meta: r.meta })),
          missing[i] ?? [],
        ),
      );
    } finally {
      records.free();
    }
  }

  /**
   * Each rule's outcome for each record (SPEC.md §9.7): its value, unknown, or an evaluation error. Returns one
   * object per record, from rule id to outcome. Throws for a record strict mode rejects, as `eval` does.
   */
  outcomes(decisions: Record<string, unknown>[]): Record<string, Outcome>[] {
    const { records } = this.load(decisions);
    try {
      const all = this.rules.map((r) => r.rule.outcomes(records) as Outcome[]);
      return decisions.map((_, i) => Object.fromEntries(this.rules.map((r, k) => [r.id, all[k]?.[i] as Outcome])));
    } finally {
      records.free();
    }
  }

  /** Releases the compiled rules' WebAssembly memory now, instead of when they are garbage collected. Freeing twice
   * does nothing. */
  free(): void {
    for (const r of this.rules) r.rule.free();
  }

  private match(
    id: unknown,
    results: { id: string; value: unknown; meta: Record<string, unknown> }[],
    paths: string[],
  ): MatchResult {
    const warnings = paths.map(warning);
    const out: MatchResult = {
      id,
      matched: [],
      excluded: [],
      score: null,
      warnings,
      diagnostics: paths.map((field, i) => ({ code: "record_validation", field, message: warnings[i] as string })),
    };
    const mode = this.cfg.mode ?? "all";
    const isTrue = (r: { value: unknown }): boolean => r.value === true;
    switch (mode) {
      case "all":
        out.matched = results.filter(isTrue).map((r) => r.id);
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
