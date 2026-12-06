/**
 * Spike: the validator-only entry point, over the smaller WebAssembly build without evaluation.
 *
 * Call `init()` once before creating engines.
 */
import initWasm, { Engine as RawEngine, type InitInput } from "../pkg/validator/amino_wasm.js";
import { AminoError, decode, engineArgs, ILL_FORMED, type Options, toError, type Validation, wellFormed } from "./common.js";

export { AminoError };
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

  free(): void {
    this.raw.free();
  }
}
