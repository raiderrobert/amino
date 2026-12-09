/**
 * JSON between JavaScript and the core. Records keep the exact value of every number (SPEC.md §8.1), and the JSON the
 * core writes marks integers outside JavaScript's safe range and float literals so they read back exactly.
 */

/** A value JSON cannot carry, written where the core reads text that conforms to no type (SPEC.md §8.2). */
const OPAQUE = '"\\ud800"';

const MAX_DEPTH = 128;

function number(value: number): string {
  if (!Number.isFinite(value)) return value < 0 ? "-1e400" : "1e400";
  if (Number.isInteger(value) && !Number.isSafeInteger(value)) return BigInt(value).toString();
  return JSON.stringify(value);
}

function write(value: unknown, out: string[], path: unknown[], strict: boolean): void {
  const raw = JSON as unknown as { isRawJSON?: (v: unknown) => boolean };
  if (value === null || value === undefined) {
    out.push("null");
  } else if (raw.isRawJSON?.(value)) {
    out.push((value as { rawJSON: string }).rawJSON);
  } else if (typeof value === "bigint") {
    out.push(value.toString());
  } else if (typeof value === "number") {
    out.push(number(value));
  } else if (typeof value === "string" || typeof value === "boolean") {
    out.push(JSON.stringify(value));
  } else if (typeof value === "object") {
    if (path.includes(value) || path.length >= MAX_DEPTH) {
      if (strict) throw new TypeError(path.includes(value) ? "the value contains itself" : "the value nests too deeply");
      out.push(OPAQUE);
      return;
    }
    path.push(value);
    if (Array.isArray(value)) {
      out.push("[");
      value.forEach((item, i) => {
        if (i > 0) out.push(",");
        write(item, out, path, strict);
      });
      out.push("]");
    } else {
      out.push("{");
      let first = true;
      for (const [k, v] of Object.entries(value)) {
        if (v === undefined || typeof v === "function" || typeof v === "symbol") continue;
        if (!first) out.push(",");
        first = false;
        out.push(JSON.stringify(k), ":");
        write(v, out, path, strict);
      }
      out.push("}");
    }
    path.pop();
  } else if (strict) {
    throw new TypeError(`a ${typeof value} has no JSON form`);
  } else {
    out.push(OPAQUE);
  }
}

/**
 * Serializes records for the core. `JSON.stringify` writes `2 ** 60` as `1152921504606847000`, a different integer, so
 * integers outside the safe range are written from their exact value, as is a `bigint`; a value made with
 * `JSON.rawJSON` is written as given. An infinite number is written as `1e400`, which conforms to no number type. A
 * value with no JSON form, such as a container that contains itself or one nested deeper than 128 levels, is written
 * as text that conforms to no type, so it does not stop the record from being validated: in an undeclared field it is
 * ignored, and in a declared one it does not conform.
 */
export function serialize(records: readonly unknown[]): string {
  const native = JSON as unknown as { rawJSON?: (text: string) => unknown };
  if (native.rawJSON !== undefined) {
    const raw = native.rawJSON;
    const exact = (_key: string, value: unknown): unknown => {
      if (typeof value === "bigint") return raw(value.toString());
      if (typeof value !== "number") return value;
      if (!Number.isFinite(value) || (Number.isInteger(value) && !Number.isSafeInteger(value))) return raw(number(value));
      return value;
    };
    try {
      return JSON.stringify(records, exact);
    } catch (e) {
      if (!(e instanceof TypeError || e instanceof RangeError)) throw e;
    }
  }
  const out: string[] = [];
  write(records, out, [], false);
  return out.join("");
}

/** Serializes what a function returned. Throws a TypeError for a value with no JSON form. */
export function serializeValue(value: unknown): string {
  const out: string[] = [];
  write(value, out, [], true);
  return out.join("");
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
