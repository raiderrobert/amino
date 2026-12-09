/**
 * Validation and evaluation for browsers. Matches `pattern` constraints with the host's RegExp (RFC 9485
 * section 5.3) instead of bundling the `regex` crate, so it is smaller. RegExp backtracks, so a pattern such as
 * `(a|a)*b` can take exponential time on a crafted value, and the match runs synchronously on the caller's thread:
 *
 * - Never use this entry point on a server that evaluates records it did not create; use the default entry point,
 *   whose matcher runs in linear time (ADR 008). The pattern limits of SPEC.md §5.11 bound a pattern's size, not
 *   the time a backtracking match takes.
 * - In a browser, records a user did not write can still stall the page. Evaluate them in a Web Worker that can be
 *   terminated, or on the server.
 *
 * An engine refuses a schema whose patterns this browser's RegExp cannot compile, with `schema_validation`. Compiled
 * patterns are cached, at most 256 of them, across engines.
 *
 * Call `init()` once before creating engines. Results and errors carry the codes of SPEC.md §11; offsets count
 * Unicode scalar values, as in every Amino host built on the Rust core. An `Engine`, `Rule`, or `Records` holds
 * WebAssembly memory that JavaScript's garbage collector does not reclaim promptly: call `free()` on each when done,
 * especially when compiling rules per request.
 */
import initWasm, { Engine as RawEngine, type InitInput, language_version } from "../pkg/browser/amino_wasm.js";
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
