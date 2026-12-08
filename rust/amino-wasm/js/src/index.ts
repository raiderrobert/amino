/**
 * A thin TypeScript wrapper over amino-core compiled to WebAssembly, with validation and evaluation. This
 * build bundles the `regex` crate, which matches `pattern` constraints in linear time; use it on servers.
 *
 * Call `init()` once before creating engines. Results and errors carry the codes of SPEC.md §11; offsets count
 * Unicode scalar values, as in every Amino host built on the Rust core. An `Engine`, `Rule`, or `Records` holds
 * WebAssembly memory that JavaScript's garbage collector does not reclaim promptly: call `free()` on each when done,
 * especially when compiling rules per request.
 */
import initWasm, { Engine as RawEngine, type InitInput, language_version } from "../pkg/full/amino_wasm.js";
import { construct, type Options } from "./common.js";
import { Evaluator } from "./evaluator.js";

export { AminoError } from "./common.js";
export type { Code, Options, Validation } from "./common.js";
export { Records, Rule } from "./evaluator.js";
export type { Outcome, RecordReport, RecordsInput, Value } from "./evaluator.js";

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
