/**
 * JSON between JavaScript and the core, for what functions return and what the core writes. Numbers keep their exact
 * values, and the JSON the core writes marks integers outside JavaScript's safe range and float literals so they read
 * back exactly. Records go to the core in the binary form `wire.ts` writes.
 */

/** A value JSON cannot carry, written where the core reads text that conforms to no type (SPEC.md §8.2). */
const OPAQUE = '"\\ud800"';

const MAX_DEPTH = 128;

function number(value: number): string {
  if (Number.isSafeInteger(value)) return String(value);
  if (!Number.isFinite(value)) return value < 0 ? "-1e400" : "1e400";
  if (Number.isInteger(value)) return BigInt(value).toString();
  return String(value);
}

const PLAIN = /^[^"\\\u0000-\u001f\ud800-\udfff]*$/;
const keys = new Map<string, string>();

function quote(s: string): string {
  return PLAIN.test(s) ? `"${s}"` : JSON.stringify(s);
}

function key(k: string): string {
  let quoted = keys.get(k);
  if (quoted === undefined) {
    quoted = quote(k);
    if (keys.size < 4096) keys.set(k, quoted);
  }
  return quoted;
}

function write(value: unknown, path: object[], strict: boolean): string {
  switch (typeof value) {
    case "string":
      return quote(value);
    case "boolean":
      return value ? "true" : "false";
    case "number":
      return number(value);
    case "bigint":
      return value.toString();
    case "undefined":
      return "null";
    case "object":
      break;
    default:
      if (strict) throw new TypeError(`a ${typeof value} has no JSON form`);
      return OPAQUE;
  }
  if (value === null) return "null";
  const raw = JSON as unknown as { isRawJSON?: (v: unknown) => boolean };
  if (raw.isRawJSON?.(value)) return (value as { rawJSON: string }).rawJSON;
  if (path.length >= MAX_DEPTH || path.includes(value)) {
    if (strict) throw new TypeError(path.includes(value) ? "the value contains itself" : "the value nests too deeply");
    return OPAQUE;
  }
  path.push(value);
  let out: string;
  if (Array.isArray(value)) {
    out = "[";
    for (let i = 0; i < value.length; i++) {
      if (i > 0) out += ",";
      out += write(value[i], path, strict);
    }
    out += "]";
  } else {
    out = "{";
    let first = true;
    for (const k in value) {
      if (!Object.hasOwn(value, k)) continue;
      const v = (value as Record<string, unknown>)[k];
      if (v === undefined) continue;
      out += `${first ? "" : ","}${key(k)}:${write(v, path, strict)}`;
      first = false;
    }
    out += "}";
  }
  path.pop();
  return out;
}

/** Serializes what a function returned. Throws a TypeError for a value with no JSON form. */
export function serializeValue(value: unknown): string {
  return write(value, [], true);
}

const BITS = new BigUint64Array(1);
const FLOAT = new Float64Array(BITS.buffer);

function revive(_key: string, value: unknown): unknown {
  if (value !== null && typeof value === "object" && !Array.isArray(value)) {
    const marked = value as { $bigint?: string; $float?: string };
    if (marked.$bigint !== undefined) return BigInt(marked.$bigint);
    if (marked.$float !== undefined) {
      BITS[0] = BigInt(marked.$float);
      return FLOAT[0];
    }
  }
  return value;
}

/** Parses JSON the core wrote: `{"$bigint":…}` becomes a `bigint` and `{"$float":…}` the number with those bits. */
export function parseCore(text: string): unknown {
  return JSON.parse(text, revive);
}

/** Like `parseCore`, but keeps each float literal as `{"$float":…}`, for text that has to say a number was a float. */
export function parseLiterals(text: string): unknown {
  return JSON.parse(text, (key, value: unknown) => {
    const marked = value as { $float?: string } | null;
    return marked !== null && typeof marked === "object" && marked.$float !== undefined ? value : revive(key, value);
  });
}

/** The number a `{"$float":…}` literal stands for. */
export function floatOf(bits: string): number {
  BITS[0] = BigInt(bits);
  return FLOAT[0] as number;
}
