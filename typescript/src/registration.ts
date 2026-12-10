/** Options, and how they reach the core: the preset, limits, and one line of text per registration. */
import { AminoError, wellFormed } from "./errors.js";
import { type Callable, register } from "./host.js";
import type { RawEngineArgs } from "./raw.js";

/** Implements a schema-declared function. It gets one argument per declared parameter, `null` for a missing one. */
export type Func = (...args: unknown[]) => unknown;

/** Implements a custom operator. A prefix operator gets one operand, an infix operator two. */
export type OperatorFn = (...args: unknown[]) => unknown;

/**
 * A custom operator (SPEC.md §6.5). Exactly one of `symbol` or `keyword` is set. `inputTypes` and `returnType` name
 * types as schema text writes them, such as `"Int"`, `"ipv4"`, or `"List[Str]"`; the type check picks among the
 * definitions of a token by operand type (SPEC.md §7.5). `fn` is needed only to evaluate.
 */
export interface OperatorDef {
  symbol?: string;
  keyword?: string;
  kind?: "infix" | "prefix";
  fn?: OperatorFn;
  bindingPower: number;
  /**
   * An infix operator's associativity. Without it, an infix operator takes the associativity of the operators
   * already at its binding power, so `"none"` at 40 beside the comparisons, and is otherwise left-associative.
   */
  associativity?: "left" | "right" | "none";
  inputTypes?: string[];
  returnType?: string;
}

/** A custom type: a name usable in schemas, the primitive it is stored as, and a validator. */
export interface TypeDef {
  name: string;
  base: "Str" | "Int" | "Float" | "Bool";
  validator: (value: unknown) => boolean;
}

export interface Options {
  /** Built-in operator preset, or an explicit list of built-in operator tokens. and, or, not are always enabled. */
  operators?: "standard" | "minimal" | string[];
  /** Custom operators. */
  customOperators?: OperatorDef[];
  /** Custom types. A built-in custom type such as `email` cannot be registered again. */
  types?: TypeDef[];
  /** Implementations for schema-declared functions. Names the schema does not declare are ignored. */
  functions?: Record<string, Func>;
  /** "loose" (default) makes non-conforming record fields missing with a warning; "strict" throws. */
  decisionsMode?: "strict" | "loose";
  /** Maximum expression nesting: a positive integer, default 100, at most 250 in these WebAssembly builds. */
  maxDepth?: number;
  /** Maximum expression length in octets of UTF-8: a positive integer, default 10000, at most 1,000,000. */
  maxLength?: number;
}

/** A custom operator with its defaults filled in, as an expression tree reports it. */
export interface ResolvedOperator {
  token: string;
  kind: "infix" | "prefix";
  /** The implementation of a custom operator; `undefined` for a built-in operator. */
  fn: OperatorFn | undefined;
  bindingPower: number;
  associativity: "left" | "right" | "none";
  inputTypes: string[];
  returnType: string;
  isSymbol: boolean;
  /** Whether this is a custom operator rather than a built-in one. Every tree the package builds sets it. */
  custom?: boolean;
}

const BUILTIN_LEVELS = new Map<unknown, "left" | "none">([
  [10, "left"],
  [20, "left"],
  [40, "none"],
]);

function text(value: unknown, what: string): string {
  if (typeof value !== "string") throw new AminoError("config", `${what} must be a string`);
  if (/[\t\n]/.test(value)) throw new AminoError("config", `${what} cannot contain a tab or a line break`);
  if (!wellFormed(value)) throw new AminoError("config", `${what} contains a lone surrogate`);
  return value;
}

/**
 * Type text as the core takes it. A tab is whitespace in type text, as a space is (spec/grammar/schema.peg), but separates the
 * fields of a registration, so it is written as a space.
 */
function typeText(value: unknown): string {
  return text(typeof value === "string" ? value.replaceAll("\t", " ") : value, "a type");
}

/** A limit as the core takes it: a positive integer that fits in 32 bits. The core applies its own maximum. */
function limit(value: number | undefined, fallback: number, what: string): number {
  if (value === undefined) return fallback;
  if (!Number.isInteger(value) || value < 1 || value > 0xffffffff) {
    throw new AminoError("config", `${what} must be a positive integer, got ${String(value)}`);
  }
  return value;
}

/**
 * The preset as the core reads it: a name, or an explicit list written as a line break followed by each token and a
 * line break, so that the list `["standard"]`, a list holding an empty token, and the empty list stay distinct.
 */
function preset(value: Options["operators"]): string {
  if (value === undefined) return "standard";
  if (Array.isArray(value)) return `\n${value.map((t) => `${text(t, "an operator token")}\n`).join("")}`;
  if (value !== "standard" && value !== "minimal") {
    throw new AminoError("config", `unknown operator preset "${String(value)}"`);
  }
  return value;
}

/** Fills in an operator's defaults. Throws AminoError `config` for a definition the core cannot take. */
export function resolveOperators(defs: readonly OperatorDef[]): ResolvedOperator[] {
  const out: ResolvedOperator[] = [];
  for (const d of defs) {
    const hasSymbol = d.symbol !== undefined && d.symbol !== "";
    const hasKeyword = d.keyword !== undefined && d.keyword !== "";
    if (hasSymbol === hasKeyword) throw new AminoError("config", "an operator needs exactly one of symbol or keyword");
    const kind = d.kind ?? "infix";
    if (kind !== "infix" && kind !== "prefix") {
      throw new AminoError("operator_conflict", `an operator's fixity must be infix or prefix, got ${String(kind)}`);
    }
    if (d.associativity !== undefined && !["left", "right", "none"].includes(d.associativity)) {
      throw new AminoError("config", `operator associativity must be left, right, or none, got ${String(d.associativity)}`);
    }
    const inputTypes = d.inputTypes;
    if (!Array.isArray(inputTypes) || inputTypes.includes("*")) {
      throw new AminoError(
        "config",
        "operator input types must name types, as in schema text; the '*' wildcard is not supported",
      );
    }
    const earlier = out.find((e) => e.kind === "infix" && e.bindingPower === d.bindingPower);
    const associativity =
      kind === "prefix" ? "left" : (d.associativity ?? earlier?.associativity ?? BUILTIN_LEVELS.get(d.bindingPower) ?? "left");
    out.push({
      token: text((hasSymbol ? d.symbol : d.keyword) as string, "an operator token"),
      kind,
      fn: d.fn,
      bindingPower: d.bindingPower,
      associativity,
      inputTypes: inputTypes.map((t) => typeText(t)),
      returnType: typeText(d.returnType ?? "Bool"),
      isSymbol: hasSymbol,
      custom: true,
    });
  }
  return out;
}

/** The arguments the core's engine constructor takes, and the functions it may call back into. */
export interface Built {
  args: RawEngineArgs;
  callables: Callable[];
  operators: ResolvedOperator[];
}

export function build(schema: string, options: Options, evaluates: boolean): Built {
  const mode = options.decisionsMode;
  if (mode !== undefined && mode !== "strict" && mode !== "loose") {
    throw new AminoError("config", `decisions mode must be strict or loose, got "${String(mode)}"`);
  }
  const callables: Callable[] = [];
  const add = (fn: ((...args: unknown[]) => unknown) | undefined, validator: boolean): string => {
    if (fn === undefined || !evaluates) return "";
    callables.push({ fn, validator });
    return String(callables.length - 1);
  };
  const lines: string[] = [];
  for (const t of options.types ?? []) {
    lines.push(["T", text(t.name, "a type name"), text(t.base, "a base type"), add(t.validator, true)].join("\t"));
  }
  const operators = resolveOperators(options.customOperators ?? []);
  for (const op of operators) {
    const fixity = op.kind === "prefix" ? "prefix" : op.associativity;
    const bp = Number.isInteger(op.bindingPower) && op.bindingPower > 0 ? String(op.bindingPower) : "x";
    lines.push(["O", op.token, fixity, bp, op.returnType, add(op.fn, false), ...op.inputTypes].join("\t"));
  }
  for (const [name, fn] of Object.entries(options.functions ?? {})) {
    if (!/[\t\n]/.test(name) && wellFormed(name) && typeof fn === "function") lines.push(["F", name, add(fn, false)].join("\t"));
  }
  return {
    args: [
      schema,
      preset(options.operators),
      limit(options.maxLength, 10_000, "maxLength"),
      limit(options.maxDepth, 100, "maxDepth"),
      mode === "strict",
      lines.filter((l) => !l.startsWith("F\t") || l.split("\t")[2] !== "").join("\n"),
      register(callables),
    ],
    callables,
    operators,
  };
}
