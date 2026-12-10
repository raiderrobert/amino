/** What each WebAssembly build exports, as the rest of the package uses it. */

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

export interface RawEngine {
  check(text: string): string;
  free(): void;
}

export interface RawEvaluator extends RawEngine {
  tree(text: string): string;
  export(): string;
  compile(text: string): RawRule;
  load(recordsJson: string): RawRecords;
  validate_record(recordJson: string): string;
}

export type RawEngineArgs = [
  schema: string,
  operators: string,
  maxLength: number,
  maxDepth: number,
  strict: boolean,
  registrations: string,
  engine: number,
];

/** A loaded WebAssembly build that validates. */
export interface ValidatorRuntime {
  Engine: new (...args: RawEngineArgs) => RawEngine;
  languageVersion(): string;
}

/** A loaded WebAssembly build that also evaluates. */
export interface EvaluatorRuntime {
  Engine: new (...args: RawEngineArgs) => RawEvaluator;
  languageVersion(): string;
  parseSchema(text: string): string;
}
