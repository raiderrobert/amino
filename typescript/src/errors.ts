/**
 * Every failure amino reports is an AminoError with a code: one of the error codes of SPEC.md §11, or `config` for an
 * option or registration the core refuses.
 */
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
  readonly code: Code;
  /** The field path a record validation error is about, when it has one. */
  readonly field: string | undefined;
  /** Where in the text the error is, counted in Unicode scalar values, when it has a position. */
  readonly offset: number | null;
  /** The message without the code in front of it. */
  readonly detail: string;

  constructor(code: Code, message: string, field?: string, offset: number | null = null) {
    super(field === undefined ? `${code}: ${message}` : `${code}: ${message} (field "${field}")`);
    this.name = "AminoError";
    this.code = code;
    this.field = field;
    this.offset = offset;
    this.detail = message;
  }
}

export function isAminoError(e: unknown): e is AminoError {
  return e instanceof AminoError;
}

/** The result of validating an expression: its type, or the error that rejected it. */
export type Validation = { ok: true; type: string } | { ok: false; code: Code; message: string; offset: number | null };

/** Reads the core's `ok\t<type>` or `err\t<code>\t<offset>\t<message>`. */
export function decode(encoded: string): Validation {
  if (encoded.startsWith("ok\t")) return { ok: true, type: encoded.slice(3) };
  const [, code, offset, ...message] = encoded.split("\t");
  return { ok: false, code: code as Code, message: message.join("\t"), offset: offset === "" ? null : Number(offset) };
}

/** Turns an error the core threw into an AminoError, and rethrows anything else. */
export function toError(e: unknown): AminoError {
  if (e instanceof AminoError) return e;
  if (typeof e === "string" && e.startsWith("err\t")) {
    const v = decode(e);
    if (!v.ok) return new AminoError(v.code, v.message, undefined, v.offset);
  }
  throw e;
}

/** A JavaScript string with a lone surrogate is not a sequence of Unicode scalar values (SPEC.md §4.1). */
export function wellFormed(s: string): boolean {
  const native = (s as string & { isWellFormed?: () => boolean }).isWellFormed;
  if (native !== undefined) return native.call(s);
  for (let i = 0; i < s.length; i++) {
    const c = s.charCodeAt(i);
    if (c >= 0xd800 && c <= 0xdbff) {
      const d = s.charCodeAt(i + 1);
      if (!(d >= 0xdc00 && d <= 0xdfff)) return false;
      i++;
    } else if (c >= 0xdc00 && c <= 0xdfff) {
      return false;
    }
  }
  return true;
}

export const ILL_FORMED = "text contains a lone surrogate, which is not a Unicode scalar value";

/** What a callback threw, as text, whatever it threw: an `Error` as its name and message, anything else as a string. */
export function describeThrown(e: unknown): string {
  try {
    return e instanceof Error ? `${e.name}: ${e.message}` : String(e);
  } catch {
    return "a value that cannot be shown as text";
  }
}
