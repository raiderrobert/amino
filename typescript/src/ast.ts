/** The typed tree of a checked expression, which targets walk. */
import { parseCore } from "./json.js";
import type { ResolvedOperator } from "./registration.js";

/**
 * One node of a parsed expression. Every node carries its static type as SPEC.md §7 names it: "Bool", "Int",
 * "Float", "Str", a custom type name, a struct name, or a list type such as "List[Int|Float]" for the literal
 * `[1, 2.5]`.
 */
export type Node = Literal | Variable | Unary | Binary | Call | Presence;

/** A literal's value. An integer outside JavaScript's safe range is a `bigint`. */
export type LiteralValue = number | bigint | string | boolean | LiteralValue[];

export interface Literal {
  node: "literal";
  value: LiteralValue;
  type: string;
}

export interface Variable {
  node: "variable";
  name: string;
  type: string;
}

export interface Unary {
  node: "unary";
  op: string;
  operand: Node;
  type: string;
  /** The definition the type check selected (SPEC.md §7.5). */
  def: ResolvedOperator;
}

export interface Binary {
  node: "binary";
  op: string;
  left: Node;
  right: Node;
  type: string;
  /** The definition the type check selected (SPEC.md §7.5). */
  def: ResolvedOperator;
}

export interface Call {
  node: "call";
  name: string;
  args: Node[];
  type: string;
}

/** `operand is missing`, or `operand is not missing` when `negated` (SPEC.md §6.7). */
export interface Presence {
  node: "presence";
  operand: Node;
  negated: boolean;
  type: "Bool";
}

function builtin(token: string, kind: "infix" | "prefix"): ResolvedOperator {
  const level: Record<string, [number, "left" | "none", string[]]> = {
    or: [10, "left", ["Bool", "Bool"]],
    and: [20, "left", ["Bool", "Bool"]],
    not: [30, "left", ["Bool"]],
    in: [40, "none", ["*", "List"]],
    "not in": [40, "none", ["*", "List"]],
    contains: [40, "none", ["Str", "Str"]],
  };
  const [bindingPower, associativity, inputTypes] = (Object.hasOwn(level, token) ? level[token] : undefined) ?? [40, "none", ["*", "*"]];
  return {
    token,
    kind,
    fn: undefined,
    bindingPower,
    associativity,
    inputTypes,
    returnType: "Bool",
    isSymbol: !/^[a-z]/.test(token),
    custom: false,
  };
}

type RawNode =
  | ["literal", LiteralValue, string]
  | ["field", string, string]
  | ["call", string, number, string]
  | ["prefix" | "infix", string, number | null, string]
  | ["presence", boolean];

/** Rebuilds a tree from the core's post-order listing. `operators` are the custom operators in registration order. */
export function buildTree(listing: string, operators: readonly ResolvedOperator[]): Node {
  const stack: Node[] = [];
  for (const n of parseCore(listing) as RawNode[]) {
    switch (n[0]) {
      case "literal":
        stack.push({ node: "literal", value: n[1], type: n[2] });
        break;
      case "field":
        stack.push({ node: "variable", name: n[1], type: n[2] });
        break;
      case "call":
        stack.push({ node: "call", name: n[1], args: stack.splice(stack.length - n[2], n[2]), type: n[3] });
        break;
      case "presence":
        stack.push({ node: "presence", operand: stack.pop() as Node, negated: n[1], type: "Bool" });
        break;
      default: {
        const [kind, token, custom, type] = n;
        const def = custom === null ? builtin(token, kind) : (operators[custom] as ResolvedOperator);
        if (kind === "prefix") {
          stack.push({ node: "unary", op: token, operand: stack.pop() as Node, type, def });
        } else {
          const right = stack.pop() as Node;
          stack.push({ node: "binary", op: token, left: stack.pop() as Node, right, type, def });
        }
      }
    }
  }
  return stack.pop() as Node;
}
