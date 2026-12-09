/** A schema's declarations, as the core parses them (SPEC.md §5). */
import { AminoError } from "./errors.js";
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

const PRIMITIVES: Record<string, Kind> = { Int: "Int", Float: "Float", Str: "Str", Bool: "Bool" };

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

function literalText(v: unknown): string {
  if (isFloat(v)) return floatText(floatOf(v.$float));
  if (Array.isArray(v)) return `[${v.map(literalText).join(", ")}]`;
  if (typeof v === "string") return `'${v}'`;
  if (typeof v === "number" && !Number.isInteger(v)) return floatText(v);
  return String(v);
}

function snapshot(v: unknown): unknown {
  return Array.isArray(v) ? v.map(snapshot) : v;
}

function sameValue(a: unknown, b: unknown): boolean {
  if (Array.isArray(a) && Array.isArray(b)) return a.length === b.length && a.every((x, i) => sameValue(x, b[i]));
  return Object.is(a, b);
}

function field(f: RawField, literals: WeakMap<Field, Map<string, { value: unknown; text: string }>>): Field {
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
      : { name: f.field, kind: PRIMITIVES[t.name] ?? "Custom", typeName: t.name, elementTypes: [], constraints, optional: t.optional };
  literals.set(out, new Map(f.constraints.map(([k, v]) => [k, { value: snapshot(constraints[k]), text: literalText(v) }])));
  return out;
}

const NAMES = new Set(["Int", "Float", "Str", "Bool", "List"]);

/**
 * A parsed .amn document. `loadSchema` validates it fully (SPEC.md §5.8); `validate` checks only names, references,
 * and cycles, as it always has. The arrays are the schema: change them and call `validate` to rebuild the lookups,
 * and `export` writes what they hold.
 */
export class Schema {
  readonly fields: Field[] = [];
  readonly structs: StructDef[] = [];
  readonly functions: FunctionDef[] = [];

  private literals = new WeakMap<Field, Map<string, { value: unknown; text: string }>>();
  private structMap = new Map<string, StructDef>();
  private paths = new Map<string, Field>();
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

  private index(): void {
    this.structMap = new Map(this.structs.map((st) => [st.name, st]));
    this.paths = new Map();
    for (const f of this.fields) {
      this.paths.set(f.name, f);
      if (this.structMap.has(f.typeName)) this.indexStruct(f.name, f.typeName, new Set([f.typeName]));
    }
    this.funcMap = new Map(this.functions.map((f) => [f.name, f]));
  }

  private indexStruct(prefix: string, structName: string, seen: Set<string>): void {
    for (const f of this.structMap.get(structName)?.fields ?? []) {
      const key = `${prefix}.${f.name}`;
      this.paths.set(key, f);
      if (this.structMap.has(f.typeName) && !seen.has(f.typeName)) {
        this.indexStruct(key, f.typeName, new Set([...seen, f.typeName]));
      }
    }
  }

  /** Field at a dotted path, or undefined. */
  lookup(path: string): Field | undefined {
    return this.paths.get(path);
  }

  lookupFunction(name: string): FunctionDef | undefined {
    return this.funcMap.get(name);
  }

  isStruct(name: string): boolean {
    return this.structMap.has(name);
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
    const visit = (name: string, visiting: Set<string>): void => {
      if (visiting.has(name)) fail(`circular struct reference involving "${name}"`);
      for (const f of structs.get(name)?.fields ?? []) {
        if (structs.has(f.typeName)) visit(f.typeName, new Set([...visiting, name]));
      }
    };
    for (const name of [...structs.keys()].sort()) visit(name, new Set());
    this.index();
  }

  /** The schema as .amn text (SPEC.md §5.10): structs, then fields, then functions, one per line. */
  export(): string {
    const fieldText = (f: Field): string => {
      const known = this.literals.get(f);
      const c = Object.entries(f.constraints)
        .map(([k, v]) => {
          const literal = known?.get(k);
          return `${k}: ${literal !== undefined && sameValue(literal.value, v) ? literal.text : literalText(v)}`;
        })
        .join(", ");
      return `${f.name}: ${f.typeName}${f.optional ? "?" : ""}${c ? ` {${c}}` : ""}`;
    };
    const lines = [
      ...this.structs.map((st) => `struct ${st.name} { ${st.fields.map(fieldText).join(", ")} }`),
      ...this.fields.map(fieldText),
      ...this.functions.map(
        (f) =>
          `${f.name}: (${f.params.map((p) => `${p.name}: ${p.typeName}${p.optional ? "?" : ""}`).join(", ")}) -> ${f.returnType}${f.returnOptional ? "?" : ""}`,
      ),
    ];
    return lines.join("\n");
  }
}
