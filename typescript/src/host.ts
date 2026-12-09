/**
 * The functions an engine calls back into: custom type validators, function implementations, and custom operator
 * implementations. The core keeps only an engine number and an index; the functions stay here, held by the engine
 * object and its compiled rules, so JavaScript's garbage collector can reclaim an engine whose callbacks refer back
 * to it.
 */
import { describeThrown } from "./errors.js";
import { parseCore, serializeValue } from "./json.js";

export interface Callable {
  fn: (...args: unknown[]) => unknown;
  /** A validator's result is read as true or false; anything else's is the function's value. */
  validator: boolean;
}

const engines = new Map<number, WeakRef<Callable[]>>();
const finalizer = new FinalizationRegistry<number>((id) => engines.delete(id));
let next = 0;

/** Registers an engine's functions and returns the number the core calls them by, or 0 when there are none. */
export function register(callables: Callable[]): number {
  if (callables.length === 0) return 0;
  next += 1;
  engines.set(next, new WeakRef(callables));
  finalizer.register(callables, next);
  return next;
}

/** The dispatcher every WebAssembly build that evaluates calls JavaScript through. */
export const host = {
  /** Never throws: an exception must not unwind through the core, which would leave the engine unusable. */
  call(engine: number, index: number, args: string): string {
    try {
      return dispatch(engine, index, args);
    } catch {
      return "err\tthe function failed in a way that cannot be reported";
    }
  },
};

function dispatch(engine: number, index: number, args: string): string {
  const callable = engines.get(engine)?.deref()?.[index];
  if (callable === undefined) return "err\tthe engine's functions were reclaimed";
  let result: unknown;
  try {
    result = callable.fn(...(parseCore(args) as unknown[]));
  } catch (e) {
    return `err\t${describeThrown(e)}`;
  }
  if (callable.validator) return result ? "ok\ttrue" : "ok\tfalse";
  try {
    return `ok\t${serializeValue(result)}`;
  } catch (e) {
    return `err\treturned a value with no JSON form: ${describeThrown(e)}`;
  }
}
