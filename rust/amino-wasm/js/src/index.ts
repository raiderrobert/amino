/**
 * Spike: a thin TypeScript wrapper over amino-core compiled to WebAssembly: validation and evaluation.
 *
 * Call `init()` once before creating engines. Results and errors carry the codes of SPEC.md §11; offsets count
 * Unicode scalar values, as in every Amino host built on the Rust core. `validator.js` is the smaller entry point
 * for browsers that only validate.
 */
import initWasm, { Engine as RawEngine, type InitInput, Records, type Rule as RawRule } from "../pkg/full/amino_wasm.js";
import { AminoError, decode, engineArgs, ILL_FORMED, type Options, toError, type Validation, wellFormed } from "./common.js";

export { AminoError, Records };
export type { Code, Options, Validation } from "./common.js";

/** Loads the WebAssembly module: a URL, a Response, bytes, or a compiled module. Defaults to the file beside the glue. */
export async function init(source?: InitInput): Promise<void> {
  await initWasm(source === undefined ? undefined : { module_or_path: source });
}

export class Engine {
  private readonly raw: RawEngine;

  constructor(schema: string, options: Options = {}) {
    const args = engineArgs(schema, options);
    try {
      this.raw = new RawEngine(...args);
    } catch (e) {
      throw toError(e);
    }
  }

  /** Parses and type-checks an expression without throwing: the call a composer makes on every keystroke. */
  validate(text: string): Validation {
    if (!wellFormed(text)) return { ok: false, code: "syntax", message: ILL_FORMED, offset: null };
    return decode(this.raw.check(text));
  }

  /** Validates records once, for evaluation by many rules with `Rule.filter`. Throws AminoError. */
  load(records: readonly unknown[]): Records {
    try {
      return this.raw.load(JSON.stringify(records));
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

  free(): void {
    this.raw.free();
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
      flags = records instanceof Records ? this.raw.filter_loaded(records) : this.raw.filter(JSON.stringify(records));
    } catch (e) {
      throw toError(e);
    }
    return Array.from(flags, (f) => f === 1);
  }

  free(): void {
    this.raw.free();
  }
}
