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
  free(): void;
}

export interface RawEvaluator extends RawEngine {
  compile(text: string): RawRule;
  load(recordsJson: string): RawRecords;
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
      return new Records(this.raw.load(JSON.stringify(records)));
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

  /** Validates each record in the engine's mode, or takes records from `Engine.load`, and reports which match. */
  filter(records: readonly unknown[] | Records): boolean[] {
    let flags: Uint8Array;
    try {
      flags = records instanceof Records ? this.raw.filter_loaded(records.raw) : this.raw.filter(JSON.stringify(records));
    } catch (e) {
      throw toError(e);
    }
    return Array.from(flags, (f) => f === 1);
  }

  free(): void {
    this.raw.free();
  }
}
