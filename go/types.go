package amino

// TypeDef is a custom type (SPEC.md §5.7): a name usable in schemas, the primitive type it is stored as, and a
// validator that accepts or rejects a value of that type: an int64, float64, string, or bool.
type TypeDef struct {
	Name      string
	Base      string // "Str", "Int", "Float", or "Bool"
	Validator func(any) bool
}

// builtinTypes are the custom types every engine has (SPEC.md §5.7), with their base types.
var builtinTypes = []string{"ipv4", "ipv6", "cidr", "email", "uuid"}
