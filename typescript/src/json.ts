/**
 * JSON between JavaScript and the core. Records keep the exact value of every number (SPEC.md §8.1), and the JSON the
 * core writes marks integers outside JavaScript's safe range and float literals so they read back exactly.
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

/** The value of a `JSON.rawJSON` primitive: an integer outside the safe range is a `bigint`, as the core reads it. */
function rawValue(text: string): unknown {
  if (/^-?\d+$/.test(text)) {
    const n = BigInt(text);
    return n >= BigInt(Number.MIN_SAFE_INTEGER) && n <= BigInt(Number.MAX_SAFE_INTEGER) ? Number(n) : n;
  }
  return JSON.parse(text) as unknown;
}

/**
 * Where `write` puts the copy of what it read, when asked: plain objects and arrays of the values it wrote. Every key
 * becomes an own data property, `__proto__` included.
 */
interface Copy {
  value: unknown;
}

function write(value: unknown, path: object[], strict: boolean, copy?: Copy): string {
  if (copy !== undefined) copy.value = value;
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
      if (copy !== undefined) copy.value = undefined;
      return OPAQUE;
  }
  if (value === null) return "null";
  const raw = JSON as unknown as { isRawJSON?: (v: unknown) => boolean };
  if (raw.isRawJSON?.(value)) {
    const text = (value as { rawJSON: string }).rawJSON;
    if (copy !== undefined) copy.value = rawValue(text);
    return text;
  }
  if (path.length >= MAX_DEPTH || path.includes(value)) {
    if (strict) throw new TypeError(path.includes(value) ? "the value contains itself" : "the value nests too deeply");
    if (copy !== undefined) copy.value = undefined;
    return OPAQUE;
  }
  path.push(value);
  let out: string;
  if (Array.isArray(value)) {
    const items: unknown[] | undefined = copy === undefined ? undefined : [];
    out = "[";
    for (let i = 0; i < value.length; i++) {
      if (i > 0) out += ",";
      const child: Copy | undefined = items === undefined ? undefined : { value: undefined };
      out += write(value[i], path, strict, child);
      if (items !== undefined) items.push(child?.value);
    }
    out += "]";
    if (copy !== undefined) copy.value = items;
  } else {
    const fields: [string, unknown][] | undefined = copy === undefined ? undefined : [];
    out = "{";
    let first = true;
    for (const k in value) {
      if (!Object.hasOwn(value, k)) continue;
      const v = (value as Record<string, unknown>)[k];
      if (v === undefined) continue;
      const child: Copy | undefined = fields === undefined ? undefined : { value: undefined };
      out += `${first ? "" : ","}${key(k)}:${write(v, path, strict, child)}`;
      fields?.push([k, child?.value]);
      first = false;
    }
    out += "}";
    if (fields !== undefined && copy !== undefined) copy.value = Object.fromEntries(fields);
  }
  path.pop();
  return out;
}

/**
 * Serializes records for the core, the same way on every runtime. Each record's own enumerable properties are read
 * directly: `toJSON` is never called, so a `Date` or an object with a `toJSON` method is read as the object it is.
 * `undefined` makes a property absent and an array element null; every array position is written. Numbers keep their
 * exact values: an integer outside the safe range, a `bigint`, and a value made with `JSON.rawJSON` reach the core as
 * written, and an infinite number is written as `1e400`, which conforms to no number type. A value with no JSON form,
 * such as a function, a symbol, a container that contains itself, or one nested deeper than 128 levels, is written as
 * text that conforms to no type: in an undeclared field it is ignored, and in a declared one it does not conform.
 */
export function serialize(records: readonly unknown[]): string {
  return write(records, [], false);
}

/** What `serializeRecords` read while it wrote. */
export interface Read {
  /**
   * When given, gets for each record a copy of the values written for its fields, each read once: exactly what the
   * core validates.
   */
  fields?: Record<string, unknown>[];
  /** Gets each record's `id`, read once. */
  ids: unknown[];
}

/**
 * Serializes records as `serialize` does, reading each property once. With `declared`, only those top-level fields
 * are written, since the core ignores the others. With `read`, returns what was read, so that a caller can work with
 * the same values the core validated rather than read the records again.
 */
export function serializeRecords(records: readonly unknown[], declared?: ReadonlySet<string>, read?: Read): string {
  let out = "[";
  for (let i = 0; i < records.length; i++) {
    if (i > 0) out += ",";
    const record = records[i];
    const isObject = record !== null && typeof record === "object" && !Array.isArray(record);
    const raw = JSON as unknown as { isRawJSON?: (v: unknown) => boolean };
    if (!isObject || raw.isRawJSON?.(record)) {
      out += write(record, [], false);
      read?.fields?.push({});
      read?.ids.push(undefined);
      continue;
    }
    const fields: [string, unknown][] | undefined = read?.fields === undefined ? undefined : [];
    let id: unknown;
    let sawId = false;
    let text = "{";
    let first = true;
    for (const k in record) {
      if (!Object.hasOwn(record, k) || (declared !== undefined && !declared.has(k))) continue;
      const v = (record as Record<string, unknown>)[k];
      if (k === "id") {
        id = v;
        sawId = true;
      }
      if (v === undefined) continue;
      const child: Copy | undefined = fields === undefined ? undefined : { value: undefined };
      text += `${first ? "" : ","}${key(k)}:${write(v, [record], false, child)}`;
      fields?.push([k, child?.value]);
      first = false;
    }
    out += `${text}}`;
    if (read !== undefined) {
      if (fields !== undefined) read.fields?.push(Object.fromEntries(fields));
      read.ids.push(sawId ? id : (record as Record<string, unknown>)["id"]);
    }
  }
  return `${out}]`;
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
