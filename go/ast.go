package amino

import "github.com/raiderrobert/amino/go/internal/core"

// Node is one node of a checked expression. Every node carries its static type (SPEC.md §7): "Bool", "Int",
// "Float", "Str", a list type such as "List[Int]", a custom type name, or a struct name. Targets walk this tree.
type Node interface {
	TypeName() string
}

// Literal is a constant. Value is int64, float64, string, bool, or []any for a list literal, whose elements are
// themselves those types. Type is the literal's static type; a list literal's is a list type with one member per
// element, such as "List[Str|Str]" for ['a', 'b'].
type Literal struct {
	Value any
	Type  string
}

// Variable is a field reference, possibly dotted.
type Variable struct {
	Name string
	Type string
}

// Unary is a prefix operator applied to one operand.
type Unary struct {
	Op      string
	Operand Node
	Type    string
	// Def is the definition the type check selected: a registered custom operator, or one describing the built-in
	// operator, whose Fn is nil.
	Def *OperatorDef
}

// Binary is an infix operator applied to two operands.
type Binary struct {
	Op    string
	Left  Node
	Right Node
	Type  string
	// Def is the definition the type check selected: a registered custom operator, or one describing the built-in
	// operator, whose Fn is nil.
	Def *OperatorDef
}

// Call is a call to a schema-declared function.
type Call struct {
	Name string
	Args []Node
	Type string
}

// Presence is the presence test (SPEC.md §6.7): "x is missing", or "x is not missing" when Negated.
type Presence struct {
	Operand Node
	Negated bool
}

func (n *Literal) TypeName() string  { return n.Type }
func (n *Variable) TypeName() string { return n.Type }
func (n *Unary) TypeName() string    { return n.Type }
func (n *Binary) TypeName() string   { return n.Type }
func (n *Call) TypeName() string     { return n.Type }
func (n *Presence) TypeName() string { return "Bool" }

// buildTree rebuilds a tree from the core's post-order listing. custom holds the registered custom operators in
// registration order.
func buildTree(r *core.Reader, custom []*OperatorDef) (Node, bool) {
	n := r.Len()
	stack := make([]Node, 0, 16)
	pop := func() Node {
		if len(stack) == 0 {
			return nil
		}
		top := stack[len(stack)-1]
		stack = stack[:len(stack)-1]
		return top
	}
	for k := 0; k < n && !r.Err(); k++ {
		switch r.U8() {
		case 'L':
			v := r.Value()
			stack = append(stack, &Literal{Value: v, Type: r.Str()})
		case 'F':
			path := r.Str()
			stack = append(stack, &Variable{Name: path, Type: r.Str()})
		case 'C':
			name, argc := r.Str(), r.Len()
			if argc > len(stack) {
				return nil, false
			}
			args := append([]Node{}, stack[len(stack)-argc:]...)
			stack = stack[:len(stack)-argc]
			stack = append(stack, &Call{Name: name, Args: args, Type: r.Str()})
		case 'P':
			token, index := r.Str(), r.I64()
			def := operatorFor(token, "prefix", index, custom)
			stack = append(stack, &Unary{Op: token, Operand: pop(), Type: r.Str(), Def: def})
		case 'I':
			token, index := r.Str(), r.I64()
			def := operatorFor(token, "infix", index, custom)
			right := pop()
			stack = append(stack, &Binary{Op: token, Left: pop(), Right: right, Type: r.Str(), Def: def})
		case 'N':
			negated := r.U8() == 1
			stack = append(stack, &Presence{Operand: pop(), Negated: negated})
		default:
			return nil, false
		}
	}
	if r.Err() || len(stack) != 1 || stack[0] == nil {
		return nil, false
	}
	return stack[0], true
}
