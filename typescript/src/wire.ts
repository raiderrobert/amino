/**
 * Records in the binary form the core reads without parsing text (`amino_core::wire`): numbers as their bits and
 * strings as UTF-8. Values mean what they meant as JSON text in earlier versions: numbers keep their exact values, and
 * a value with no JSON form conforms to no type (SPEC.md §8.1, §8.2).
 */

/**
 * How many arrays and objects may enclose a value in a record, the record included. A container nested deeper is
 * written as a value that conforms to no type, where the core's JSON reader stopped: 128 levels counting the array of
 * records.
 */
const MAX_DEPTH = 127;
const START = 1 << 16;
const KEEP = 1 << 20;

const NULL = 0;
const FALSE = 1;
const TRUE = 2;
const INT = 3;
const FLOAT = 4;
const STR = 5;
const LIST = 6;
const OBJECT = 7;
const OPAQUE = 8;
const DECIMAL = 9;
const FIELDS = 10;

const encoder = new TextEncoder();
const hasOwn = Object.prototype.hasOwnProperty;
const isRawJSON = (JSON as unknown as { isRawJSON?: (v: unknown) => boolean }).isRawJSON ?? (() => false);

function isWellFormed(s: string): boolean {
  const native = (s as string & { isWellFormed?: () => boolean }).isWellFormed;
  if (native !== undefined) return native.call(s);
  for (let i = 0; i < s.length; i++) {
    const c = s.charCodeAt(i);
    if (c >= 0xd800 && c <= 0xdbff) {
      const d = s.charCodeAt(i + 1);
      if (!(d >= 0xdc00 && d <= 0xdfff)) return false;
      i++;
    } else if (c >= 0xdc00 && c <= 0xdfff) return false;
  }
  return true;
}

/** The value of a `JSON.rawJSON` primitive: an integer outside the safe range is a `bigint`, as the core reads it. */
function rawValue(text: string): unknown {
  if (/^-?\d+$/.test(text)) {
    const n = BigInt(text);
    return n >= BigInt(Number.MIN_SAFE_INTEGER) && n <= BigInt(Number.MAX_SAFE_INTEGER) ? Number(n) : n;
  }
  return JSON.parse(text) as unknown;
}

/** What `encodeRecords` read while it wrote. */
export interface Read {
  /**
   * When given, gets for each record a copy of the values written for its fields, each read once: exactly what the
   * core validates.
   */
  fields?: Record<string, unknown>[];
  /** Gets each record's `id`, read once. */
  ids: unknown[];
}

/** Where `value` puts the copy of what it read, when asked: plain objects and arrays of the values it wrote. */
interface Copy {
  value: unknown;
}

class Writer {
  bytes = new Uint8Array(START);
  view = new DataView(this.bytes.buffer);
  at = 0;

  reserve(n: number): void {
    if (this.at + n <= this.bytes.length) return;
    let size = this.bytes.length * 2;
    while (size < this.at + n) size *= 2;
    const bytes = new Uint8Array(size);
    bytes.set(this.bytes.subarray(0, this.at));
    this.bytes = bytes;
    this.view = new DataView(bytes.buffer);
  }

  u8(v: number): void {
    this.reserve(1);
    this.bytes[this.at++] = v;
  }

  u32(v: number): void {
    this.reserve(4);
    this.view.setUint32(this.at, v, true);
    this.at += 4;
  }

  /** Room for a `u32` written later with `patch`; returns where it is. */
  hole(): number {
    this.reserve(4);
    this.at += 4;
    return this.at - 4;
  }

  patch(at: number, v: number): void {
    this.view.setUint32(at, v, true);
  }

  float(v: number): void {
    this.reserve(9);
    this.bytes[this.at] = FLOAT;
    this.view.setFloat64(this.at + 1, v, true);
    this.at += 9;
  }

  bigint(v: bigint): void {
    if (BigInt.asIntN(64, v) === v) {
      this.reserve(9);
      this.bytes[this.at] = INT;
      this.view.setBigInt64(this.at + 1, v, true);
      this.at += 9;
    } else {
      this.u8(DECIMAL);
      this.ascii(v.toString());
    }
  }

  /** ASCII text, such as decimal digits, after its `u32` length. */
  ascii(s: string): void {
    const n = s.length;
    this.reserve(4 + n);
    this.view.setUint32(this.at, n, true);
    this.at += 4;
    for (let i = 0; i < n; i++) this.bytes[this.at + i] = s.charCodeAt(i);
    this.at += n;
  }

  /**
   * A string's UTF-8 bytes after their `u32` length, or false, having written nothing, for a string that is not
   * well formed, with an unpaired surrogate.
   */
  utf8(s: string): boolean {
    const n = s.length;
    this.reserve(4 + 3 * n);
    const bytes = this.bytes;
    const start = this.at + 4;
    let i = 0;
    if (n <= 64) {
      for (; i < n; i++) {
        const c = s.charCodeAt(i);
        if (c >= 0x80) break;
        bytes[start + i] = c;
      }
    }
    let written = i;
    if (i < n) {
      if (!isWellFormed(s)) return false;
      written += encoder.encodeInto(i === 0 ? s : s.slice(i), bytes.subarray(start + i)).written;
    }
    this.view.setUint32(this.at, written, true);
    this.at = start + written;
    return true;
  }

  /** A string value. One that is not well formed conforms to no type. */
  string(s: string): void {
    this.u8(STR);
    if (!this.utf8(s)) this.bytes[this.at - 1] = OPAQUE;
  }

  /** An object's property name. One that is not well formed is written as bytes that are not UTF-8. */
  key(k: string): void {
    if (this.utf8(k)) return;
    this.u32(1);
    this.u8(0xff);
  }

  raw(text: string): void {
    if (text === "null") this.u8(NULL);
    else if (text === "true") this.u8(TRUE);
    else if (text === "false") this.u8(FALSE);
    else if (text.startsWith('"')) this.string(JSON.parse(text) as string);
    else {
      this.u8(DECIMAL);
      this.ascii(text);
    }
  }

  /**
   * Writes one value. Its own enumerable properties are read directly, each once: `toJSON` is never called.
   * `undefined` makes a property absent and an array element null. A value with no JSON form, such as a function, a
   * symbol, a container that contains itself, or one nested deeper than `MAX_DEPTH` allows, is written as a value
   * that conforms to no type. `path` holds the containers that enclose the value, its record first.
   */
  value(value: unknown, path: object[], copy?: Copy): void {
    if (copy !== undefined) copy.value = value;
    switch (typeof value) {
      case "string":
        this.string(value);
        return;
      case "boolean":
        this.u8(value ? TRUE : FALSE);
        return;
      case "number":
        this.float(value);
        return;
      case "bigint":
        this.bigint(value);
        return;
      case "undefined":
        this.u8(NULL);
        return;
      case "object":
        break;
      default:
        if (copy !== undefined) copy.value = undefined;
        this.u8(OPAQUE);
        return;
    }
    if (value === null) {
      this.u8(NULL);
      return;
    }
    if (isRawJSON(value)) {
      const text = (value as { rawJSON: string }).rawJSON;
      if (copy !== undefined) copy.value = rawValue(text);
      this.raw(text);
      return;
    }
    if (path.length >= MAX_DEPTH || path.includes(value)) {
      if (copy !== undefined) copy.value = undefined;
      this.u8(OPAQUE);
      return;
    }
    path.push(value);
    if (Array.isArray(value)) {
      const items: unknown[] | undefined = copy === undefined ? undefined : [];
      this.u8(LIST);
      const count = this.hole();
      let i = 0;
      for (; i < value.length; i++) {
        const child: Copy | undefined = items === undefined ? undefined : { value: undefined };
        this.value(value[i], path, child);
        if (items !== undefined) items.push(child?.value);
      }
      this.patch(count, i);
      if (copy !== undefined) copy.value = items;
    } else {
      const fields: [string, unknown][] | undefined = copy === undefined ? undefined : [];
      this.u8(OBJECT);
      const count = this.hole();
      let n = 0;
      for (const k in value) {
        if (!hasOwn.call(value, k)) continue;
        const v = (value as Record<string, unknown>)[k];
        if (v === undefined) continue;
        const child: Copy | undefined = fields === undefined ? undefined : { value: undefined };
        this.key(k);
        this.value(v, path, child);
        fields?.push([k, child?.value]);
        n++;
      }
      this.patch(count, n);
      if (fields !== undefined && copy !== undefined) copy.value = Object.fromEntries(fields);
    }
    path.pop();
  }
}

let spare: Writer | undefined = new Writer();

/**
 * Writes records for the core as `amino_core::wire` reads a batch: each record an object given by its fields at the
 * positions `positions` numbers, the schema's top-level fields in order, or any other value. Other properties are left
 * out, since the core ignores them. With `read`, returns what was read, so that a caller can work with the same
 * values the core validated rather than read the records again. The bytes are valid until the next call.
 */
export function encodeRecords(
  records: readonly unknown[],
  positions: ReadonlyMap<string, number>,
  read?: Read,
): Uint8Array {
  const w = spare ?? new Writer();
  spare = undefined;
  try {
    w.at = 0;
    const count = w.hole();
    const path: object[] = [records];
    let i = 0;
    for (; i < records.length; i++) {
      const record = records[i];
      const isObject = record !== null && typeof record === "object" && !Array.isArray(record);
      if (!isObject || isRawJSON(record)) {
        w.value(record, []);
        read?.fields?.push({});
        read?.ids.push(undefined);
        continue;
      }
      const fields: [string, unknown][] | undefined = read?.fields === undefined ? undefined : [];
      let id: unknown;
      let sawId = false;
      w.u8(FIELDS);
      const count = w.hole();
      let n = 0;
      path[0] = record;
      for (const k in record) {
        if (!hasOwn.call(record, k)) continue;
        const position = positions.get(k);
        if (position === undefined) continue;
        const v = (record as Record<string, unknown>)[k];
        if (k === "id") {
          id = v;
          sawId = true;
        }
        if (v === undefined) continue;
        w.u32(position);
        n++;
        if (fields === undefined) {
          if (typeof v === "number") w.float(v);
          else if (typeof v === "string") w.string(v);
          else w.value(v, path);
          continue;
        }
        const child: Copy = { value: undefined };
        w.value(v, path, child);
        fields.push([k, child.value]);
      }
      w.patch(count, n);
      if (read !== undefined) {
        if (fields !== undefined) read.fields?.push(Object.fromEntries(fields));
        read.ids.push(sawId ? id : (record as Record<string, unknown>)["id"]);
      }
    }
    w.patch(count, i);
    return w.bytes.subarray(0, w.at);
  } finally {
    if (w.bytes.length <= KEEP) spare = w;
  }
}
