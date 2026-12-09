/**
 * The default entry point: validation and evaluation over the `full` WebAssembly build, which matches `pattern`
 * constraints with the `regex` crate in linear time. Use it on servers and in Node.
 *
 * Loads the WebAssembly module with top-level `await`, from the file beside it, before the module finishes loading.
 */
import { EvaluatingEngine } from "./engine.js";
import { AminoError, ILL_FORMED, toError, wellFormed } from "./errors.js";
import type { Options } from "./registration.js";
import { runtime } from "./runtime/full-web.js";
import { Schema } from "./schema.js";

export * from "./public.js";

export class Engine extends EvaluatingEngine {
  constructor(schemaText: string, options: Options = {}) {
    super(runtime, schemaText, options);
  }
}

/** Parses and validates schema text and builds an Engine. Throws AminoError. */
export function loadSchema(schemaText: string, options: Options = {}): Engine {
  return new Engine(schemaText, options);
}

/** Parses schema text without validating it (SPEC.md §5). Throws AminoError `schema_parse`. */
export function parseSchema(text: string): Schema {
  if (typeof text !== "string" || !wellFormed(text)) throw new AminoError("schema_parse", ILL_FORMED);
  try {
    return new Schema(runtime.parseSchema(text));
  } catch (e) {
    throw toError(e);
  }
}

/** The version of SPEC.md the core follows. */
export function languageVersion(): string {
  return runtime.languageVersion();
}
