package amino

// OperatorFunc implements a custom operator for evaluation. A prefix operator receives one argument and an infix
// operator two, each a value of the operator's input type: int64, float64, string, bool, []any, or map[string]any.
// Its result is read as a value of the operator's result type; an error makes the outcome an evaluation error.
type OperatorFunc func(args ...any) (any, error)

// OperatorDef describes an operator. Register a custom operator (SPEC.md §6.5) with WithOperator: exactly one of
// Symbol or Keyword is set, InputTypes and ReturnType name types as schema text writes them, such as "Int", "ipv4",
// or "List[Str]", and Fn implements it. The type check picks among the definitions of a token by operand type
// (SPEC.md §7.5). In an expression tree, the Def of a built-in operator describes it, with Fn nil.
type OperatorDef struct {
	Symbol  string
	Keyword string
	// Kind is "infix" (the default) or "prefix".
	Kind string
	// Fn implements the operator; nil registers it for parsing only, and evaluating it is an evaluation error.
	Fn           OperatorFunc
	BindingPower int
	// Associativity is "left", "right", or "none", for an infix operator. Without it, an infix operator takes the
	// associativity of the operators already at its binding power, so "none" at 40 beside the comparisons, and is
	// otherwise left-associative.
	Associativity string
	InputTypes    []string
	// ReturnType defaults to "Bool".
	ReturnType string
	// Custom reports whether this is a custom operator rather than a built-in one. Every tree sets it.
	Custom bool
}

// Token returns the text the operator is written as.
func (d *OperatorDef) Token() string {
	if d.Symbol != "" {
		return d.Symbol
	}
	return d.Keyword
}

var builtinLevels = map[int]string{10: "left", 20: "left", 40: "none"}

// resolveOperators checks custom operator definitions and fills in their defaults.
func resolveOperators(defs []OperatorDef) ([]*OperatorDef, error) {
	out := make([]*OperatorDef, 0, len(defs))
	for _, d := range defs {
		if (d.Symbol == "") == (d.Keyword == "") {
			return nil, newError(CodeConfig, "an operator needs exactly one of Symbol or Keyword")
		}
		r := d
		r.Custom = true
		r.InputTypes = append([]string{}, d.InputTypes...)
		if r.Kind == "" {
			r.Kind = "infix"
		}
		if r.Kind != "infix" && r.Kind != "prefix" {
			return nil, newError(CodeOperatorConflict, "an operator's fixity must be infix or prefix, got %q", r.Kind)
		}
		switch r.Associativity {
		case "", "left", "right", "none":
		default:
			return nil, newError(CodeConfig, "operator associativity must be left, right, or none, got %q", r.Associativity)
		}
		if len(r.InputTypes) == 0 {
			return nil, newError(CodeConfig, "operator %q needs input types, named as schema text writes them", r.Token())
		}
		for _, t := range r.InputTypes {
			if t == "*" {
				return nil, newError(CodeConfig, "operator input types must name types; the '*' wildcard is not supported")
			}
		}
		if r.ReturnType == "" {
			r.ReturnType = "Bool"
		}
		switch {
		case r.Kind == "prefix":
			r.Associativity = "left"
		case r.Associativity == "":
			r.Associativity = "left"
			if level, ok := builtinLevels[r.BindingPower]; ok {
				r.Associativity = level
			}
			for _, e := range out {
				if e.Kind == "infix" && e.BindingPower == r.BindingPower {
					r.Associativity = e.Associativity
					break
				}
			}
		}
		out = append(out, &r)
	}
	return out, nil
}

// builtinOperator describes a built-in operator for an expression tree.
func builtinOperator(token, kind string) OperatorDef {
	d := OperatorDef{Kind: kind, BindingPower: 40, Associativity: "none", InputTypes: []string{"*", "*"}, ReturnType: "Bool"}
	switch token {
	case "or":
		d.BindingPower, d.Associativity, d.InputTypes = 10, "left", []string{"Bool", "Bool"}
	case "and":
		d.BindingPower, d.Associativity, d.InputTypes = 20, "left", []string{"Bool", "Bool"}
	case "not":
		d.BindingPower, d.Associativity, d.InputTypes = 30, "left", []string{"Bool"}
	case "in", "not in":
		d.InputTypes = []string{"*", "List"}
	case "contains":
		d.InputTypes = []string{"Str", "Str"}
	}
	if token[0] >= 'a' && token[0] <= 'z' {
		d.Keyword = token
	} else {
		d.Symbol = token
	}
	return d
}

// operatorFor returns the definition a tree node selected, as a copy the node owns, so that changing it changes no
// other node and no engine.
func operatorFor(token, kind string, index int64, custom []*OperatorDef) *OperatorDef {
	var d OperatorDef
	if index >= 0 && index < int64(len(custom)) {
		d = *custom[index]
		d.InputTypes = append([]string(nil), d.InputTypes...)
	} else {
		d = builtinOperator(token, kind)
	}
	return &d
}
