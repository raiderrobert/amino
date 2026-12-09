# amino/rules/ast.py
"""The typed tree of a checked expression, which SQL targets walk.

``type_name`` is each node's static type as SPEC.md section 7.6 names it, such as ``Int``, ``ipv4``, or
``List[Int|Float]``. ``fn`` on an operator node is the implementation of the custom operator definition the type
check selected, and ``None`` for a built-in operator.
"""

import dataclasses
from collections.abc import Callable
from typing import Any


@dataclasses.dataclass
class RuleNode:
    type_name: str  # resolved type: "Bool", "Int", "ipv4", etc.


@dataclasses.dataclass
class Literal(RuleNode):
    value: Any

    def __init__(self, value: Any, type_name: str):
        self.value = value
        self.type_name = type_name


@dataclasses.dataclass
class Variable(RuleNode):
    name: str

    def __init__(self, name: str, type_name: str):
        self.name = name
        self.type_name = type_name


@dataclasses.dataclass
class BinaryOp(RuleNode):
    op_token: str
    left: RuleNode
    right: RuleNode
    fn: Callable | None

    def __init__(self, op_token: str, left: RuleNode, right: RuleNode, type_name: str, fn: Callable | None = None):
        self.op_token = op_token
        self.left = left
        self.right = right
        self.type_name = type_name
        self.fn = fn


@dataclasses.dataclass
class UnaryOp(RuleNode):
    op_token: str
    operand: RuleNode
    fn: Callable | None

    def __init__(self, op_token: str, operand: RuleNode, type_name: str, fn: Callable | None = None):
        self.op_token = op_token
        self.operand = operand
        self.type_name = type_name
        self.fn = fn


@dataclasses.dataclass
class FunctionCall(RuleNode):
    name: str
    args: list[RuleNode]

    def __init__(self, name: str, args: list[RuleNode], type_name: str):
        self.name = name
        self.args = args
        self.type_name = type_name


@dataclasses.dataclass
class PresenceTest(RuleNode):
    """``operand is missing``, or ``operand is not missing`` when ``negated`` (SPEC.md section 6.7)."""

    operand: RuleNode
    negated: bool

    def __init__(self, operand: RuleNode, negated: bool, type_name: str = "Bool"):
        self.operand = operand
        self.negated = negated
        self.type_name = type_name


@dataclasses.dataclass
class RuleAST:
    root: RuleNode
    return_type: str


def from_tree(nodes: list[tuple], return_type: str, operators: list[Callable | None]) -> RuleAST:
    """Rebuild a tree from the core's post-order listing. ``operators`` holds each custom operator's implementation in
    registration order."""
    stack: list[RuleNode] = []
    for node in nodes:
        tag = node[0]
        if tag == "literal":
            stack.append(Literal(node[1], node[2]))
        elif tag == "field":
            stack.append(Variable(node[1], node[2]))
        elif tag == "call":
            start = len(stack) - node[2]
            args = stack[start:]
            del stack[start:]
            stack.append(FunctionCall(node[1], args, node[3]))
        elif tag == "prefix":
            fn = None if node[2] is None else operators[node[2]]
            stack.append(UnaryOp(node[1], stack.pop(), node[3], fn))
        elif tag == "infix":
            fn = None if node[2] is None else operators[node[2]]
            right = stack.pop()
            stack.append(BinaryOp(node[1], stack.pop(), right, node[3], fn))
        else:
            stack.append(PresenceTest(stack.pop(), node[1]))
    return RuleAST(root=stack.pop(), return_type=return_type)
