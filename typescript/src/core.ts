/**
 * A thin layer over a WebAssembly build, shaped like SPEC.md rather than like the public API. The public API is built
 * on it, and the repository's binding checks in `rust/bench/` compare it with the Rust core directly.
 */
import { AminoError, decode, ILL_FORMED, toError, type Validation, wellFormed } from "./errors.js";
import type { Callable } from "./host.js";
import { parseCore } from "./json.js";
import type { RawEngine, RawEvaluator, RawRecords, RawRule } from "./raw.js";
import { encodeRecords, type Read } from "./wire.js";

/** A value an expression evaluates to. An `Int` outside JavaScript's safe integer range is a `bigint`. */
export type Value = boolean | number | bigint | string;

/**
 * An expression's outcome for one record (SPEC.md §9.7): its value, unknown, an evaluation error, or the
 * `record_validation` error strict mode rejected the record with.
 */
export type CoreOutcome =
  | { kind: "value"; value: Value }
  | { kind: "unknown" }
  | { kind: "error"; code: "evaluation"; message: string }
  | { kind: "rejected"; code: "record_validation"; message: string };

/**
 * What record validation reported (SPEC.md §8.5): the field paths loose mode made missing, each a warning with the
 * code `record_validation`, or the error strict mode rejected the record with and the paths that did not conform.
 */
export type RecordReport =
  | { ok: true; warnings: string[] }
  | { ok: false; code: "record_validation"; message: string; paths: string[] };

/** Records: JavaScript values, JSON text of an array (its numbers read exactly as written), or `load`'s result. */
export type RecordsInput = readonly unknown[] | string | CoreRecords;

function report(raw: { warnings?: string[]; message?: string; paths?: string[] }): RecordReport {
  return raw.warnings !== undefined
    ? { ok: true, warnings: raw.warnings }
    : { ok: false, code: "record_validation", message: raw.message ?? "", paths: raw.paths ?? [] };
}

function outcome(raw: { value?: Value; int?: string; error?: string; rejected?: string }): CoreOutcome {
  if (raw.int !== undefined) {
    const n = BigInt(raw.int);
    const safe = n >= BigInt(Number.MIN_SAFE_INTEGER) && n <= BigInt(Number.MAX_SAFE_INTEGER);
    return { kind: "value", value: safe ? Number(n) : n };
  }
  if (raw.value !== undefined) return { kind: "value", value: raw.value };
  if (raw.error !== undefined) return { kind: "error", code: "evaluation", message: raw.error };
  if (raw.rejected !== undefined) return { kind: "rejected", code: "record_validation", message: raw.rejected };
  return { kind: "unknown" };
}

const FREED = "the engine was freed";

/** Validation, which every build has. */
export class CoreValidator<R extends RawEngine = RawEngine> {
  private released = false;

  /** @internal */
  constructor(
    private readonly handle: R,
    readonly callables: readonly Callable[] = [],
  ) {}

  /** The WebAssembly engine. Throws AminoError `config` once the engine is freed. */
  get raw(): R {
    if (this.released) throw new AminoError("config", FREED);
    return this.handle;
  }

  get freed(): boolean {
    return this.released;
  }

  /** Parses and type-checks an expression without throwing: the call a composer makes on every keystroke. */
  validate(text: string): Validation {
    if (!wellFormed(text)) return { ok: false, code: "syntax", message: ILL_FORMED, offset: null };
    return decode(this.raw.check(text));
  }

  /** Releases the engine's WebAssembly memory now. Freeing twice does nothing; using the engine after throws. */
  free(): void {
    if (this.released) return;
    this.released = true;
    this.handle.free();
  }
}

/** Records validated once by `CoreEvaluator.load`, bound to that engine. */
export class CoreRecords {
  private released = false;

  /** @internal */
  constructor(private readonly handle: RawRecords) {}

  get raw(): RawRecords {
    if (this.released) throw new AminoError("config", "the records were freed");
    return this.handle;
  }

  get length(): number {
    return this.raw.length;
  }

  /** What validation reported for each record. */
  reports(): RecordReport[] {
    const out: RecordReport[] = [];
    for (let i = 0; i < this.length; i++) out.push({ ok: true, warnings: [] });
    for (const [i, r] of this.issues()) out[i] = r;
    return out;
  }

  /** What validation reported for the records it did not accept whole: a report for each, by index. */
  issues(): [number, RecordReport][] {
    const text = this.raw.issues();
    if (text === "") return [];
    return (JSON.parse(text) as [number, Parameters<typeof report>[0]][]).map(([i, r]) => [i, report(r)]);
  }

  free(): void {
    if (this.released) return;
    this.released = true;
    this.handle.free();
  }
}

export class CoreEvaluator extends CoreValidator<RawEvaluator> {
  private positions: ReadonlyMap<string, number> | undefined;

  /** The engine's schema as schema text (SPEC.md §5.10). */
  export(): string {
    return this.raw.export();
  }

  /** Validates one record in the engine's mode (SPEC.md §8.5). */
  validateRecord(record: unknown): RecordReport {
    const loaded = this.load([record]);
    try {
      return loaded.reports()[0] as RecordReport;
    } finally {
      loaded.free();
    }
  }

  /**
   * Validates records once, for evaluation by many rules with `CoreRule.filter` and `CoreRule.outcomes`. With `read`,
   * also returns each record's `id` and, when asked, the values validated, as `encodeRecords` reads them.
   */
  load(records: readonly unknown[] | string, read?: Read): CoreRecords {
    try {
      if (typeof records === "string") return new CoreRecords(this.raw.load(records));
      return new CoreRecords(this.raw.load_wire(encodeRecords(records, this.fieldPositions(), read)));
    } catch (e) {
      throw toError(e);
    }
  }

  /** The position of each of the schema's top-level fields, as `encodeRecords` numbers them. */
  private fieldPositions(): ReadonlyMap<string, number> {
    if (this.positions === undefined) {
      const names = this.raw.fields();
      this.positions = new Map(names === "" ? [] : names.split("\n").map((n, i) => [n, i]));
    }
    return this.positions;
  }

  /** Compiles an expression for evaluation. Throws AminoError. */
  compile(text: string): CoreRule {
    if (!wellFormed(text)) throw new AminoError("syntax", ILL_FORMED);
    try {
      return new CoreRule(this.raw.compile(text), this);
    } catch (e) {
      throw toError(e);
    }
  }

  /** Parses and type-checks an expression; returns its type and the core's post-order listing of its tree. */
  tree(text: string): { type: string; listing: string } {
    if (!wellFormed(text)) throw new AminoError("syntax", ILL_FORMED);
    let out: string;
    try {
      out = this.raw.tree(text);
    } catch (e) {
      throw toError(e);
    }
    const tab = out.indexOf("\t");
    return { type: out.slice(0, tab), listing: out.slice(tab + 1) };
  }
}

/** A compiled expression. It keeps its engine, which holds the functions the expression may call. */
export class CoreRule {
  private released = false;

  /** @internal */
  constructor(
    private readonly handle: RawRule,
    readonly engine: CoreEvaluator,
  ) {}

  /** The WebAssembly rule. Throws AminoError `config` once the rule or its engine is freed. */
  get raw(): RawRule {
    if (this.released) throw new AminoError("config", "the rule was freed");
    if (this.engine.freed) throw new AminoError("config", FREED);
    return this.handle;
  }

  get type(): string {
    return this.raw.result_type;
  }

  /**
   * Validates each record in the engine's mode and reports which match (SPEC.md §9.8). Throws AminoError
   * `type_mismatch` for an expression whose type is not `Bool`, and `config` for records another engine loaded.
   */
  filter(records: RecordsInput): boolean[] {
    if (!(records instanceof CoreRecords)) return this.once(records, (loaded) => this.filter(loaded));
    let flags: Uint8Array;
    try {
      flags = this.raw.filter_loaded(records.raw);
    } catch (e) {
      throw toError(e);
    }
    const out: boolean[] = [];
    for (let i = 0; i < flags.length; i++) out.push(flags[i] === 1);
    return out;
  }

  /** Each record's outcome, for an expression of any type (SPEC.md §9.7). */
  outcomes(records: RecordsInput): CoreOutcome[] {
    if (!(records instanceof CoreRecords)) return this.once(records, (loaded) => this.outcomes(loaded));
    let text: string;
    try {
      text = this.raw.outcomes_loaded(records.raw);
    } catch (e) {
      throw toError(e);
    }
    return (parseCore(text) as Parameters<typeof outcome>[0][]).map(outcome);
  }

  private once<T>(records: readonly unknown[] | string, f: (loaded: CoreRecords) => T): T {
    void this.raw;
    const loaded = this.engine.load(records);
    try {
      return f(loaded);
    } finally {
      loaded.free();
    }
  }

  free(): void {
    if (this.released) return;
    this.released = true;
    this.handle.free();
  }
}
