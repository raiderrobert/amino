/** A schema's declarations, as the core parses them (SPEC.md §5). */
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
  returnOptional: boolean;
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
  return String(v);
}

function fieldText(f: RawField): string {
  const c = f.constraints.map(([k, v]) => `${k}: ${literalText(v)}`).join(", ");
  return `${f.field}: ${typeText(f.type)}${c ? ` {${c}}` : ""}`;
}

function field(f: RawField): Field {
  const t = f.type;
  const constraints = Object.fromEntries(f.constraints.map(([k, v]) => [k, toValue(v)]));
  if ("list" in t) {
    return {
      name: f.field,
      kind: "List",
      typeName: typeText(t, false),
      elementTypes: t.list.map((e) => typeText(e)),
      constraints,
      optional: t.optional,
    };
  }
  return { name: f.field, kind: PRIMITIVES[t.name] ?? "Custom", typeName: t.name, elementTypes: [], constraints, optional: t.optional };
}

/** A parsed .amn document. The engine validates it (SPEC.md §5.8). */
export class Schema {
  readonly fields: Field[] = [];
  readonly structs: StructDef[] = [];
  readonly functions: FunctionDef[] = [];

  private readonly lines: string[] = [];
  private readonly structMap = new Map<string, StructDef>();
  private readonly paths = new Map<string, Field>();
  private readonly funcMap = new Map<string, FunctionDef>();

  /** @internal Builds a schema from the declarations the core's parser returns as JSON. */
  constructor(declarations: string) {
    const decls = parseLiterals(declarations) as RawDecl[];
    const structLines: string[] = [];
    const fieldLines: string[] = [];
    for (const d of decls) {
      if ("field" in d) {
        this.fields.push(field(d));
        fieldLines.push(fieldText(d));
      } else if ("struct" in d) {
        this.structs.push({ name: d.struct, fields: d.fields.map(field) });
        structLines.push(`struct ${d.struct} { ${d.fields.map(fieldText).join(", ")} }`);
      } else {
        this.functions.push({
          name: d.function,
          params: d.params.map(([name, t]) => ({ name, typeName: typeText(t, false), optional: t.optional })),
          returnType: typeText(d.result, false),
          returnOptional: d.result.optional,
        });
      }
    }
    const fnLines = this.functions.map(
      (f) =>
        `${f.name}: (${f.params.map((p) => `${p.name}: ${p.typeName}${p.optional ? "?" : ""}`).join(", ")}) -> ${f.returnType}${f.returnOptional ? "?" : ""}`,
    );
    this.lines = [...structLines, ...fieldLines, ...fnLines];
    for (const s of this.structs) this.structMap.set(s.name, s);
    for (const f of this.fields) {
      this.paths.set(f.name, f);
      if (this.structMap.has(f.typeName)) this.indexStruct(f.name, f.typeName, new Set([f.typeName]));
    }
    for (const f of this.functions) this.funcMap.set(f.name, f);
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

  /** The schema as .amn text (SPEC.md §5.10): structs, then fields, then functions, one per line. */
  export(): string {
    return this.lines.join("\n");
  }
}
