/**
 * The validator-only entry point, over the smallest WebAssembly build, for browsers that only validate.
 *
 * Call `init()` once before creating engines. Results and errors carry the codes of SPEC.md §11; offsets count
 * Unicode scalar values, as in every Amino host built on the Rust core. An `Engine` holds WebAssembly memory that
 * JavaScript's garbage collector does not reclaim promptly: call `free()` when done with it.
 */
import initWasm, { Engine as RawEngine, type InitInput, language_version } from "../pkg/validator/amino_wasm.js";
import { construct, type Options, Validator } from "./common.js";

export { AminoError } from "./common.js";
export type { Code, Options, Validation } from "./common.js";

/** Loads the WebAssembly module: a URL, a Response, bytes, or a compiled module. Defaults to the file beside the glue. */
export async function init(source?: InitInput): Promise<void> {
  await initWasm(source === undefined ? undefined : { module_or_path: source });
}

/** The version of SPEC.md the core follows. */
export function languageVersion(): string {
  return language_version();
}

export class Engine extends Validator {
  constructor(schema: string, options: Options = {}) {
    super(construct(RawEngine, schema, options));
  }
}
