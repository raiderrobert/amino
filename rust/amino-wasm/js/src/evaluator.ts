/** Evaluation, shared by the builds that have it: `full` (the `regex` crate) and `browser` (the host's RegExp). */
import { AminoError, ILL_FORMED, type RawEngine, toError, Validator, wellFormed } from "./common.js";

export interface RawRecords {
  readonly length: number;
  free(): void;
}

export interface RawRule {
  readonly result_type: string;
  filter(recordsJson: string): Uint8Array;
  filter_loaded(records: RawRecords): Uint8Array;
  outcomes(recordsJson: string): Uint8Array;
  outcomes_loaded(records: RawRecords): Uint8Array;
  free(): void;
}

export interface RawEvaluator extends RawEngine {
  compile(text: string): RawRule;
  load(recordsJson: string): RawRecords;
}

/** An expression's outcome for one record (SPEC.md §9.7), or `rejected` when strict validation rejected the record. */
export type Outcome = "false" | "true" | "unknown" | "error" | "rejected";

const OUTCOMES: readonly Outcome[] = ["false", "true", "unknown", "error", "rejected"];

/**
 * Serializes records for the core. `JSON.stringify` writes an unpaired surrogate as a `\u` escape, which the core
 * reads as a string that is not a sequence of Unicode scalar values and so conforms to no type (SPEC.md §8.2).
 * Numbers made with `JSON.rawJSON` keep their exact digits.
 */
function serialize(records: readonly unknown[]): string {
  return JSON.stringify(records);
}

/** Records validated once by `Engine.load`, for evaluation by many rules. */
export class Records {
  constructor(readonly raw: RawRecords) {}

  get length(): number {
    return this.raw.length;
  }

  free(): void {
    this.raw.free();
  }
}

export class Evaluator extends Validator<RawEvaluator> {
  /** Validates records once, for evaluation by many rules with `Rule.filter`. Throws AminoError. */
  load(records: readonly unknown[]): Records {
    try {
      return new Records(this.raw.load(serialize(records)));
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
   * Validates each record in the engine's mode, or takes records from `Engine.load`, and reports which match.
   * Throws AminoError `type_mismatch` for an expression whose type is not `Bool`.
   */
  filter(records: readonly unknown[] | Records): boolean[] {
    let flags: Uint8Array;
    try {
      flags = records instanceof Records ? this.raw.filter_loaded(records.raw) : this.raw.filter(serialize(records));
    } catch (e) {
      throw toError(e);
    }
    return Array.from(flags, (f) => f === 1);
  }

  /** Each record's outcome. Throws AminoError `type_mismatch` for an expression whose type is not `Bool`. */
  outcomes(records: readonly unknown[] | Records): Outcome[] {
    let codes: Uint8Array;
    try {
      codes =
        records instanceof Records ? this.raw.outcomes_loaded(records.raw) : this.raw.outcomes(serialize(records));
    } catch (e) {
      throw toError(e);
    }
    return Array.from(codes, (c) => OUTCOMES[c] as Outcome);
  }

  free(): void {
    this.raw.free();
  }
}
