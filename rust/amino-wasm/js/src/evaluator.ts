/** Evaluation, shared by the builds that have it: `full` (the `regex` crate) and `browser` (the host's RegExp). */
import { AminoError, ILL_FORMED, type RawEngine, toError, Validator, wellFormed } from "./common.js";

export interface RawRecords {
  readonly length: number;
  reports(): string;
  free(): void;
}

export interface RawRule {
  readonly result_type: string;
  filter(recordsJson: string): Uint8Array;
  filter_loaded(records: RawRecords): Uint8Array;
  outcomes(recordsJson: string): string;
  outcomes_loaded(records: RawRecords): string;
  free(): void;
}

export interface RawEvaluator extends RawEngine {
  compile(text: string): RawRule;
  load(recordsJson: string): RawRecords;
  validate_record(recordJson: string): string;
}

/** A value an expression evaluates to. An `Int` outside JavaScript's safe integer range is a `bigint`. */
export type Value = boolean | number | bigint | string;

/**
 * An expression's outcome for one record (SPEC.md §9.7): its value, unknown, an evaluation error, or the
 * `record_validation` error strict mode rejected the record with.
 */
export type Outcome =
  | { kind: "value"; value: Value }
  | { kind: "unknown" }
  | { kind: "error"; code: "evaluation"; message: string }
  | { kind: "rejected"; code: "record_validation"; message: string };

/**
 * What record validation reported (SPEC.md §8.5): the field paths loose mode made missing, each a warning with the
 * code `record_validation`, or the error strict mode rejected the record with.
 */
export type RecordReport = { ok: true; warnings: string[] } | { ok: false; code: "record_validation"; message: string };

/** Records: JavaScript values, JSON text of an array (its numbers read exactly as written), or `Engine.load`'s. */
export type RecordsInput = readonly unknown[] | string | Records;

function json(value: unknown, out: string[], path: unknown[]): void {
  const raw = JSON as unknown as { isRawJSON?: (v: unknown) => boolean };
  if (value === null || value === undefined) {
    out.push("null");
  } else if (raw.isRawJSON?.(value)) {
    out.push((value as { rawJSON: string }).rawJSON);
  } else if (typeof value === "bigint") {
    out.push(value.toString());
  } else if (typeof value === "number") {
    if (!Number.isFinite(value)) out.push(value < 0 ? "-1e400" : "1e400");
    else if (Object.is(value, -0)) out.push("-0.0");
    else if (Number.isInteger(value) && !Number.isSafeInteger(value)) out.push(BigInt(value).toString());
    else out.push(JSON.stringify(value));
  } else if (typeof value === "string" || typeof value === "boolean") {
    out.push(JSON.stringify(value));
  } else if (typeof value === "object") {
    if (path.includes(value)) throw new AminoError("config", "a record contains a cycle", null);
    if (path.length >= 128) throw new AminoError("config", "a record is nested more than 128 deep", null);
    path.push(value);
    if (Array.isArray(value)) {
      out.push("[");
      value.forEach((item, i) => {
        if (i > 0) out.push(",");
        json(item, out, path);
      });
      out.push("]");
    } else {
      out.push("{");
      let first = true;
      for (const [k, v] of Object.entries(value)) {
        if (v === undefined || typeof v === "function" || typeof v === "symbol") continue;
        if (!first) out.push(",");
        first = false;
        out.push(JSON.stringify(k), ":");
        json(v, out, path);
      }
      out.push("}");
    }
    path.pop();
  } else {
    out.push("null");
  }
}

/**
 * Serializes records for the core, keeping the exact value of every number (SPEC.md §8.1). `JSON.stringify` writes
 * `2 ** 60` as `1152921504606847000`, a different integer, so integers outside the safe range are written from their
 * exact value, as is a `bigint`, and `-0` keeps its sign, which `JSON.stringify` drops. An infinite number is written as `1e400`, which conforms to no number type, and a
 * string with an unpaired surrogate as a `\u` escape, which the core reads as text that is not a sequence of Unicode
 * scalar values and so conforms to no type (SPEC.md §8.2). A value made with `JSON.rawJSON` is written as given.
 * Where `JSON.rawJSON` exists, `JSON.stringify` does the work with a replacer; elsewhere a slower serializer
 * written here does. A record that contains itself, or nests too deeply to serialize, is AminoError `config`.
 */
export function serialize(records: readonly unknown[]): string {
  const native = JSON as unknown as { rawJSON?: (text: string) => unknown };
  if (native.rawJSON !== undefined) {
    const raw = native.rawJSON;
    const exact = (_key: string, value: unknown): unknown => {
      if (typeof value === "bigint") return raw(value.toString());
      if (typeof value !== "number") return value;
      if (!Number.isFinite(value)) return raw(value < 0 ? "-1e400" : "1e400");
      if (Object.is(value, -0)) return raw("-0.0");
      if (Number.isInteger(value) && !Number.isSafeInteger(value)) return raw(BigInt(value).toString());
      return value;
    };
    try {
      return JSON.stringify(records, exact);
    } catch (e) {
      if (e instanceof TypeError || e instanceof RangeError) {
        throw new AminoError("config", `records cannot be serialized: ${e.message}`, null);
      }
      throw e;
    }
  }
  const out: string[] = [];
  json(records, out, []);
  return out.join("");
}

function asJson(records: readonly unknown[] | string): string {
  return typeof records === "string" ? records : serialize(records);
}

function report(raw: { warnings?: string[]; code?: string; message?: string }): RecordReport {
  return raw.warnings !== undefined
    ? { ok: true, warnings: raw.warnings }
    : { ok: false, code: "record_validation", message: raw.message ?? "" };
}

function outcome(raw: { value?: Value; int?: string; unknown?: boolean; error?: string; rejected?: string }): Outcome {
  if (raw.int !== undefined) {
    const n = BigInt(raw.int);
    return { kind: "value", value: n >= BigInt(Number.MIN_SAFE_INTEGER) && n <= BigInt(Number.MAX_SAFE_INTEGER) ? Number(n) : n };
  }
  if (raw.value !== undefined) return { kind: "value", value: raw.value };
  if (raw.error !== undefined) return { kind: "error", code: "evaluation", message: raw.error };
  if (raw.rejected !== undefined) return { kind: "rejected", code: "record_validation", message: raw.rejected };
  return { kind: "unknown" };
}

/** Records validated once by `Engine.load`, bound to that engine, for evaluation by many of its rules. */
export class Records {
  constructor(readonly raw: RawRecords) {}

  get length(): number {
    return this.raw.length;
  }

  /** What validation reported for each record. */
  reports(): RecordReport[] {
    return (JSON.parse(this.raw.reports()) as Parameters<typeof report>[0][]).map(report);
  }

  free(): void {
    this.raw.free();
  }
}

export class Evaluator extends Validator<RawEvaluator> {
  /** Validates one record in the engine's mode (SPEC.md §8.5). Throws AminoError `config` for a cycle. */
  validateRecord(record: unknown): RecordReport {
    try {
      return report(JSON.parse(this.raw.validate_record(serialize([record]).slice(1, -1))));
    } catch (e) {
      throw toError(e);
    }
  }

  /** Validates records once, for evaluation by many rules with `Rule.filter` and `Rule.outcomes`. */
  load(records: readonly unknown[] | string): Records {
    try {
      return new Records(this.raw.load(asJson(records)));
    } catch (e) {
      throw toError(e);
    }
  }

  /** Compiles an expression for evaluation. Throws AminoError. */
  compile(text: string): Rule {
    if (!wellFormed(text)) throw new AminoError("syntax", ILL_FORMED, null);
    try {
      return new Rule(this.raw.compile(text));
    } catch (e) {
      throw toError(e);
    }
  }
}

export class Rule {
  constructor(private readonly raw: RawRule) {}

  get type(): string {
    return this.raw.result_type;
  }

  /**
   * Validates each record in the engine's mode and reports which match (SPEC.md §9.8). Throws AminoError
   * `type_mismatch` for an expression whose type is not `Bool`, and `config` for records another engine loaded.
   */
  filter(records: RecordsInput): boolean[] {
    let flags: Uint8Array;
    try {
      flags = records instanceof Records ? this.raw.filter_loaded(records.raw) : this.raw.filter(asJson(records));
    } catch (e) {
      throw toError(e);
    }
    return Array.from(flags, (f) => f === 1);
  }

  /** Each record's outcome, for an expression of any type (SPEC.md §9.7). */
  outcomes(records: RecordsInput): Outcome[] {
    let text: string;
    try {
      text = records instanceof Records ? this.raw.outcomes_loaded(records.raw) : this.raw.outcomes(asJson(records));
    } catch (e) {
      throw toError(e);
    }
    return (JSON.parse(text) as Parameters<typeof outcome>[0][]).map(outcome);
  }

  free(): void {
    this.raw.free();
  }
}
