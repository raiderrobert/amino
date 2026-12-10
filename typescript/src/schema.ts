/** A schema's declarations, as the core parses them (SPEC.md §5). */
import { AminoError, wellFormed } from "./errors.js";
import { floatOf, parseLiterals } from "./json.js";

export type Kind = "Int" | "Float" | "Str" | "Bool" | "List" | "Custom";

export interface Field {
  name: string;
  /** `Custom` for a field of a struct or custom type. */
  kind: Kind;
  /** "Int", "List[Str]", "Address", "email" */
  typeName: string;
  /** For a list field, each element type as schema text writes it, such as "Int?" */
  elementTypes: string[];
  constraints: Record<string, unknown>;
  optional: boolean;
}

export interface StructDef {
  name: string;
  fields: Field[];
}

export interface Param {
  name: string;
  typeName: string;
  optional: boolean;
}

export interface FunctionDef {
  name: string;
  params: Param[];
  returnType: string;
  /** Whether the result type is optional; every schema the package parses sets it. */
  returnOptional?: boolean;
}

type RawType = { name: string; optional: boolean } | { list: RawType[]; optional: boolean };
type RawField = { field: string; type: RawType; constraints: [string, unknown][] };
type RawDecl = RawField | { struct: string; fields: RawField[] } | { function: string; params: [string, RawType][]; result: RawType };

const PRIMITIVES = new Map<string, Kind>([
  ["Int", "Int"],
  ["Float", "Float"],
  ["Str", "Str"],
  ["Bool", "Bool"],
]);

function typeText(t: RawType, optional = true): string {
  const text = "name" in t ? t.name : `List[${t.list.map((e) => typeText(e)).join("|")}]`;
  return optional && t.optional ? `${text}?` : text;
}

function isFloat(v: unknown): v is { $float: string } {
  return v !== null && typeof v === "object" && !Array.isArray(v) && "$float" in v;
}

function toValue(v: unknown): unknown {
  if (isFloat(v)) return floatOf(v.$float);
  if (Array.isArray(v)) return v.map(toValue);
  return v;
}

/** A float literal as schema text writes it: digits, a point, and digits, with no exponent. */
function floatText(n: number): string {
  let s = String(n);
  const m = /^(-?)(\d)(?:\.(\d+))?e([+-]\d+)$/.exec(s);
  if (m !== null) {
    const [, sign = "", lead = "", frac = "", exp = "0"] = m;
    const digits = lead + frac;
    const point = 1 + Number(exp);
    if (point <= 0) s = `${sign}0.${"0".repeat(-point)}${digits}`;
    else if (point >= digits.length) s = sign + digits + "0".repeat(point - digits.length);
    else s = `${sign}${digits.slice(0, point)}.${digits.slice(point)}`;
  }
  return s.includes(".") ? s : `${s}.0`;
}

/** A literal from the core's parser, as schema text writes it. */
function literalText(v: unknown): string {
  if (isFloat(v)) return floatText(floatOf(v.$float));
  if (Array.isArray(v)) return `[${v.map(literalText).join(", ")}]`;
  if (typeof v === "string") return `'${v}'`;
  return String(v);
}

function unwritable(what: string, value: unknown, where = ""): never {
  const shown = typeof value === "bigint" ? `${value}n` : typeof value === "string" ? JSON.stringify(value) : String(value);
  throw new AminoError("schema_validation", `${what} ${shown} cannot be written as schema text${where}`);
}

const NAME = /^[A-Za-z_][A-Za-z0-9_]*$/;
const NAME_AT = /[A-Za-z_][A-Za-z0-9_]*/y;
const KEYWORDS = new Set(["and", "contains", "false", "in", "not", "or", "true"]);
const STRING = /^[^'\u0000-\u0008\u000a-\u001f\u007f-\u009f]*$/;
/** How deeply the core lets list types and list literals nest in schema text. */
const MAX_NESTING = 64;

/** Whether text is an identifier of the schema grammar: a name that is not a reserved word (SPEC.md §4.3). */
function isIdentifier(text: string): boolean {
  return NAME.test(text) && !KEYWORDS.has(text.toLowerCase()) && text !== "struct" && text !== "List";
}

function name(value: unknown): string {
  if (typeof value !== "string" || !isIdentifier(value)) unwritable("the name", value);
  return value;
}

/** Where a type that starts at `i` ends, or -1 when there is none. A list element may end with `?`. */
function typeEnd(s: string, start: number, depth: number, element: boolean): number {
  NAME_AT.lastIndex = start;
  const m = NAME_AT.exec(s);
  if (m === null) return -1;
  let i = start + m[0].length;
  if (m[0] === "List") {
    if (depth >= MAX_NESTING || s[i] !== "[") return -1;
    for (;;) {
      i = typeEnd(s, spaces(s, i + 1), depth + 1, true);
      if (i < 0) return -1;
      i = spaces(s, i);
      if (s[i] !== "|") break;
    }
    if (s[i] !== "]") return -1;
    i += 1;
  } else if (!isIdentifier(m[0])) {
    return -1;
  }
  return element && s[i] === "?" ? i + 1 : i;
}

function spaces(s: string, i: number): number {
  while (s[i] === " " || s[i] === "\t") i += 1;
  return i;
}

/** A type as schema text, checked against the grammar's `type` rule without a trailing `?`, which is written from
 * the declaration's optional flag. */
function type(value: unknown): string {
  if (typeof value !== "string" || typeEnd(value, 0, 0, false) !== value.length) unwritable("the type", value);
  return value;
}

const INT_MIN = -(2n ** 63n);
const INT_MAX = 2n ** 63n - 1n;

const BOUNDS = new Set(["min", "max", "exclusiveMin", "exclusiveMax"]);
const LITERALS = new Set(["oneOf", "const"]);
const COUNTS = new Set(["minLength", "maxLength", "exactLength", "minItems", "maxItems"]);

/** Where a constraint value goes: its key, and the base type of its field, `undefined` when that is not known. */
interface Place {
  key: string;
  base: string | undefined;
}

/**
 * Whether a float literal can stand where a constraint value goes (SPEC.md §5.6): in a bound, whatever the field's
 * type; in `oneOf` or `const` of a `Float` field, or of a custom type whose base type is not known; and nowhere else,
 * so never in a length or item count, which takes a non-negative `Int`.
 */
function floatAllowed(place: Place): boolean {
  if (BOUNDS.has(place.key)) return true;
  return LITERALS.has(place.key) && (place.base === "Float" || place.base === undefined);
}

/**
 * A number as schema text writes it, so that it reads back as the same number (SPEC.md §5.6). An integer literal must
 * be in the `Int` range, and stands for the same number in a field of any number type; a length or item count must
 * also not be negative. A float literal is written only where `floatAllowed` says one can stand, and there a `Float`
 * field's numbers are written as floats. A number that cannot be written so, such as a fraction or an integer too
 * large for `Int` in a length, or a `bigint` no float holds exactly, throws `schema_validation`.
 */
function numberText(value: number | bigint, place: Place): string {
  const fail = (): never => unwritable("the number", value, ` in ${place.key}`);
  if (typeof value === "number" && !Number.isFinite(value)) fail();
  const float = floatAllowed(place);
  if (float && place.base === "Float" && typeof value === "number") return floatText(value);
  if (typeof value === "number" && !Number.isInteger(value)) return float ? floatText(value) : fail();
  const n = BigInt(value);
  if (COUNTS.has(place.key) && n < 0n) fail();
  if (n >= INT_MIN && n <= INT_MAX) return n.toString();
  if (!float) fail();
  const nearest = Number(n);
  return Number.isFinite(nearest) && BigInt(nearest) === n ? `${n}.0` : fail();
}

/**
 * A constraint value as schema text writes it. `original` is the literal the parser read for this position, if any:
 * where the value is still the one it read, the literal is written as it was, so a float stays a float. Any other
 * number is written by `numberText`.
 */
function valueText(value: unknown, original: unknown, place: Place, depth = 0): string {
  if (Array.isArray(value)) {
    if (depth >= MAX_NESTING) unwritable("the list", value, ` in ${place.key}`);
    const pool = Array.isArray(original) ? [...original] : [];
    const items = value.map((item) => {
      const i = pool.findIndex((o) => !Array.isArray(o) && sameValue(toValue(o), item));
      return valueText(item, i < 0 ? undefined : pool.splice(i, 1)[0], place, depth + 1);
    });
    return `[${items.join(", ")}]`;
  }
  if (original !== undefined && !Array.isArray(original) && sameValue(toValue(original), value)) return literalText(original);
  switch (typeof value) {
    case "boolean":
      return String(value);
    case "bigint":
    case "number":
      return numberText(value, place);
    case "string":
      if (!STRING.test(value) || !wellFormed(value)) unwritable("the string", value);
      return `'${value}'`;
    default:
      return unwritable("the value", value);
  }
}

function sameValue(a: unknown, b: unknown): boolean {
  if (Array.isArray(a) && Array.isArray(b)) return a.length === b.length && a.every((x, i) => sameValue(x, b[i]));
  return Object.is(a, b);
}

function field(f: RawField, literals: WeakMap<Field, Map<string, unknown>>): Field {
  const t = f.type;
  const constraints = Object.fromEntries(f.constraints.map(([k, v]) => [k, toValue(v)]));
  const out: Field =
    "list" in t
      ? {
          name: f.field,
          kind: "List",
          typeName: typeText(t, false),
          elementTypes: t.list.map((e) => typeText(e)),
          constraints,
          optional: t.optional,
        }
      : { name: f.field, kind: PRIMITIVES.get(t.name) ?? "Custom", typeName: t.name, elementTypes: [], constraints, optional: t.optional };
  literals.set(out, new Map(f.constraints));
  return out;
}

const NAMES = new Set(["Int", "Float", "Str", "Bool", "List"]);

/** The custom types every engine has (SPEC.md §5.7), all based on `Str`. */
const BUILTIN_TYPES = new Set(["ipv4", "ipv6", "cidr", "email", "uuid"]);

const customBases = new WeakMap<Schema, (name: string) => string | undefined>();

/** Tells a schema the base types of its engine's custom types, so that `export` can write numbers for them. */
export function setCustomBases(schema: Schema, base: (name: string) => string | undefined): Schema {
  customBases.set(schema, base);
  return schema;
}

/**
 * A parsed .amn document. `loadSchema` validates it fully (SPEC.md §5.8); `validate` checks only names, references,
 * and cycles, as it always has. The arrays are the schema: change them and call `validate` to rebuild the lookups,
 * and `export` writes what they hold.
 */
export class Schema {
  readonly fields: Field[] = [];
  readonly structs: StructDef[] = [];
  readonly functions: FunctionDef[] = [];

  private literals = new WeakMap<Field, Map<string, unknown>>();
  private structMap = new Map<string, StructDef>();
  private topFields = new Map<string, Field>();
  private structFields = new Map<string, Map<string, Field>>();
  private funcMap = new Map<string, FunctionDef>();

  /** An empty schema, or one built from the declarations the core's parser returns as JSON. */
  constructor(declarations?: string) {
    if (declarations === undefined) return;
    for (const d of parseLiterals(declarations) as RawDecl[]) {
      if ("field" in d) {
        this.fields.push(field(d, this.literals));
      } else if ("struct" in d) {
        this.structs.push({ name: d.struct, fields: d.fields.map((f) => field(f, this.literals)) });
      } else {
        this.functions.push({
          name: d.function,
          params: d.params.map(([name, t]) => ({ name, typeName: typeText(t, false), optional: t.optional })),
          returnType: typeText(d.result, false),
          returnOptional: d.result.optional,
        });
      }
    }
    this.index();
  }

  /** Rebuilds the lookups, in time linear in the size of the declarations. */
  private index(): void {
    this.structMap = new Map(this.structs.map((st) => [st.name, st]));
    this.topFields = new Map(this.fields.map((f) => [f.name, f]));
    this.structFields = new Map(this.structs.map((st) => [st.name, new Map(st.fields.map((f) => [f.name, f]))]));
    this.funcMap = new Map(this.functions.map((f) => [f.name, f]));
  }

  /**
   * Field at a dotted path, or undefined. The path is followed one name at a time through struct fields, and a path
   * that enters the same struct twice finds nothing.
   */
  lookup(path: string): Field | undefined {
    const [first = "", ...rest] = path.split(".");
    let found = this.topFields.get(first);
    const entered = new Set<string>();
    for (const name of rest) {
      const struct = found === undefined ? undefined : this.structFields.get(found.typeName);
      if (found === undefined || struct === undefined || entered.has(found.typeName)) return undefined;
      entered.add(found.typeName);
      found = struct.get(name);
    }
    return found;
  }

  lookupFunction(name: string): FunctionDef | undefined {
    return this.funcMap.get(name);
  }

  isStruct(name: string): boolean {
    return this.structMap.has(name);
  }

  /** A field type's base type: the type itself for a primitive, `List` for a list, and a custom type's base if known:
   * the engine's, or for a built-in custom type, `Str`. */
  private baseOf(typeName: string): string | undefined {
    if (PRIMITIVES.has(typeName)) return typeName;
    if (typeName.startsWith("List[")) return "List";
    return customBases.get(this)?.(typeName) ?? (BUILTIN_TYPES.has(typeName) ? "Str" : undefined);
  }

  /**
   * Checks names, type references, and struct cycles against the given custom type names, then rebuilds the
   * lookups. Throws AminoError `schema_validation`. It does not check constraints or the rest of SPEC.md §5.8, which
   * `loadSchema` does.
   */
  validate(customTypes: Set<string> = new Set()): void {
    const structNames = new Set(this.structs.map((st) => st.name));
    const known = new Set([...NAMES, ...structNames, ...customTypes]);
    const fail = (message: string, field?: string): never => {
      throw new AminoError("schema_validation", message, field);
    };
    const seen = new Set<string>();
    for (const item of [...this.fields, ...this.structs, ...this.functions]) {
      if (seen.has(item.name)) fail(`duplicate name "${item.name}"`);
      seen.add(item.name);
    }
    const checkType = (f: Field, where: string): void => {
      if (f.kind === "Custom" && !known.has(f.typeName)) fail(`unknown type "${f.typeName}"${where}`, f.name);
    };
    for (const f of this.fields) checkType(f, "");
    for (const st of this.structs) {
      const fieldNames = new Set<string>();
      for (const f of st.fields) {
        if (fieldNames.has(f.name)) fail(`duplicate field "${f.name}" in struct "${st.name}"`);
        fieldNames.add(f.name);
        checkType(f, ` in struct "${st.name}"`);
      }
    }
    const structs = new Map(this.structs.map((st) => [st.name, st]));
    const done = new Set<string>();
    const visiting = new Set<string>();
    const visit = (name: string): void => {
      if (visiting.has(name)) fail(`circular struct reference involving "${name}"`);
      if (done.has(name)) return;
      visiting.add(name);
      for (const f of structs.get(name)?.fields ?? []) {
        if (structs.has(f.typeName)) visit(f.typeName);
      }
      visiting.delete(name);
      done.add(name);
    };
    for (const name of [...structs.keys()].sort()) visit(name);
    this.index();
  }

  /**
   * The schema as .amn text (SPEC.md §5.10): structs, then fields, then functions, one per line, written from what
   * the arrays hold. Constraints come in the order the schema wrote them, then any added ones by key. A constraint
   * value the parser read is written as it was read, so a float stays a float. Throws AminoError `schema_validation`
   * for anything schema text cannot say, such as a name that is not a name or is a reserved word, a type that does
   * not parse, or a string with a quote in it, rather than write text that means something else or does not parse.
   */
  export(): string {
    const fieldText = (f: Field): string => {
      const known = this.literals.get(f);
      const written = [...(known?.keys() ?? [])].filter((k) => Object.hasOwn(f.constraints, k));
      const added = Object.keys(f.constraints)
        .filter((k) => !written.includes(k))
        .sort();
      const c = [...written, ...added]
        .map((k) => `${name(k)}: ${valueText(f.constraints[k], known?.get(k), { key: k, base: this.baseOf(f.typeName) })}`)
        .join(", ");
      return `${name(f.name)}: ${type(f.typeName)}${f.optional ? "?" : ""}${c ? ` {${c}}` : ""}`;
    };
    const lines = [
      ...this.structs.map((st) => `struct ${name(st.name)} { ${st.fields.map(fieldText).join(", ")} }`),
      ...this.fields.map(fieldText),
      ...this.functions.map(
        (f) =>
          `${name(f.name)}: (${f.params.map((p) => `${name(p.name)}: ${type(p.typeName)}${p.optional ? "?" : ""}`).join(", ")}) -> ${type(f.returnType)}${f.returnOptional ? "?" : ""}`,
      ),
    ];
    return lines.join("\n");
  }
}
