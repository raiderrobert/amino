/**
 * The validator entry point, over the smallest WebAssembly build, for a browser that checks expressions as the user
 * types and leaves evaluation to the server.
 *
 * Loads the WebAssembly module with top-level `await`, from the file beside it, before the module finishes loading.
 */
import { ValidatingEngine } from "./engine.js";
import type { Options } from "./registration.js";
import { runtime } from "./runtime/validator-web.js";

export { AminoError, isAminoError } from "./errors.js";
export type { Code } from "./errors.js";
export type { OperatorDef, Options, TypeDef } from "./registration.js";

export class Engine extends ValidatingEngine {
  constructor(schemaText: string, options: Options = {}) {
    super(runtime, schemaText, options);
  }
}

/** Builds a validating Engine for schema text. Throws AminoError. */
export function loadSchema(schemaText: string, options: Options = {}): Engine {
  return new Engine(schemaText, options);
}

/** The version of SPEC.md the core follows. */
export function languageVersion(): string {
  return runtime.languageVersion();
}
