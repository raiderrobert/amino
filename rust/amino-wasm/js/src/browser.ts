/**
 * Validation and evaluation for browsers. Matches `pattern` constraints with the host's RegExp (RFC 9485
 * section 5.3) instead of bundling the `regex` crate, so it is smaller, but RegExp backtracks: do not use it on
 * servers that evaluate untrusted records.
 *
 * Call `init()` once before creating engines. Results and errors carry the codes of SPEC.md §11; offsets count
 * Unicode scalar values, as in every Amino host built on the Rust core.
 */
import initWasm, { Engine as RawEngine, type InitInput, language_version } from "../pkg/browser/amino_wasm.js";
import { construct, type Options } from "./common.js";
import { Evaluator } from "./evaluator.js";

export { AminoError } from "./common.js";
export type { Code, Options, Validation } from "./common.js";
export { Records, Rule } from "./evaluator.js";
export type { Outcome } from "./evaluator.js";

/** Loads the WebAssembly module: a URL, a Response, bytes, or a compiled module. Defaults to the file beside the glue. */
export async function init(source?: InitInput): Promise<void> {
  await initWasm(source === undefined ? undefined : { module_or_path: source });
}

/** The version of SPEC.md the core follows. */
export function languageVersion(): string {
  return language_version();
}

export class Engine extends Evaluator {
  constructor(schema: string, options: Options = {}) {
    super(construct(RawEngine, schema, options));
  }
}
