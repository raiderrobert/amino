/** Types and helpers shared by the full, browser, and validator-only entry points. */

export type Code =
  | "schema_parse"
  | "schema_validation"
  | "syntax"
  | "length_exceeded"
  | "depth_exceeded"
  | "unknown_field"
  | "unknown_function"
  | "unknown_operator"
  | "type_mismatch"
  | "record_validation"
  | "evaluation"
  | "unsupported"
  | "operator_conflict"
  | "config";

export class AminoError extends Error {
  constructor(
    readonly code: Code,
    message: string,
    readonly offset: number | null,
  ) {
    super(message);
    this.name = "AminoError";
  }
}

export type Validation = { ok: true; type: string } | { ok: false; code: Code; message: string; offset: number | null };

export interface Options {
  /** A preset, or a list of built-in operator tokens; `and`, `or`, and `not` are always enabled. */
  operators?: "standard" | "minimal" | string[];
  maxLength?: number;
  maxDepth?: number;
  mode?: "loose" | "strict";
}

export function decode(encoded: string): Validation {
  if (encoded.startsWith("ok\t")) return { ok: true, type: encoded.slice(3) };
  const [, code, offset, ...message] = encoded.split("\t");
  return { ok: false, code: code as Code, message: message.join("\t"), offset: offset === "" ? null : Number(offset) };
}

export function toError(e: unknown): AminoError {
  if (typeof e === "string" && e.startsWith("err\t")) {
    const v = decode(e);
    if (!v.ok) return new AminoError(v.code, v.message, v.offset);
  }
  throw e;
}

/** A JavaScript string with a lone surrogate is not a sequence of Unicode scalar values (SPEC.md §4.1). */
export function wellFormed(s: string): boolean {
  return (s as string & { isWellFormed(): boolean }).isWellFormed();
}

export const ILL_FORMED = "text contains a lone surrogate, which is not a Unicode scalar value";

type EngineArgs = [string, string, number, number, boolean];

/** The raw engine every WebAssembly build exports. */
export interface RawEngine {
  check(text: string): string;
  free(): void;
}

/** Builds a raw engine for a schema and options. Throws AminoError. */
export function construct<R>(Raw: new (...args: EngineArgs) => R, schema: string, options: Options): R {
  if (!wellFormed(schema)) throw new AminoError("schema_parse", ILL_FORMED, null);
  const ops = options.operators ?? "standard";
  try {
    return new Raw(
      schema,
      Array.isArray(ops) ? ops.join("\n") || "minimal" : ops,
      options.maxLength ?? 10_000,
      options.maxDepth ?? 100,
      options.mode === "strict",
    );
  } catch (e) {
    throw toError(e);
  }
}

/** Validation, which every build has. */
export class Validator<R extends RawEngine = RawEngine> {
  protected constructor(protected readonly raw: R) {}

  /** Parses and type-checks an expression without throwing: the call a composer makes on every keystroke. */
  validate(text: string): Validation {
    if (!wellFormed(text)) return { ok: false, code: "syntax", message: ILL_FORMED, offset: null };
    return decode(this.raw.check(text));
  }

  free(): void {
    this.raw.free();
  }
}
