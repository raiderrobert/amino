package amino

import (
	"errors"
	"fmt"
	"math"
	"math/big"
	"reflect"
	"regexp"
	"sort"
	"strconv"
	"strings"
	"unicode/utf8"

	"github.com/raiderrobert/amino/go/internal/core"
)

// Kind classifies a field's declared type.
type Kind int

const (
	KindInt Kind = iota
	KindFloat
	KindStr
	KindBool
	KindList
	KindCustom // a struct name or a custom type
)

// Field is one declared field, at the top level or inside a struct.
type Field struct {
	Name         string
	Kind         Kind
	TypeName     string   // "Int", "List[Str]", "Address", "email"
	ElementTypes []string // for a list, each element type as schema text writes it, such as "Int?"
	// Constraints maps each constraint key to its value: int64, float64, string, bool, or []any of those. A float
	// literal is a float64 and an integer literal an int64, whatever the field's type.
	Constraints map[string]any
	Optional    bool

	order []string
}

// Struct is a named group of fields usable as a type.
type Struct struct {
	Name   string
	Fields []Field
}

// Param is one declared function parameter.
type Param struct {
	Name     string
	TypeName string
	Optional bool
}

// Function is a declared function signature. The implementation is supplied with WithFunction.
type Function struct {
	Name           string
	Params         []Param
	ReturnType     string
	ReturnOptional bool
}

// Schema is a parsed .amn document. Its slices are the schema: Export writes what they hold, and Lookup reads them
// each time, so changes to them show. Changing the schema an engine returns does not change the engine.
type Schema struct {
	Fields    []Field
	Structs   []Struct
	Functions []Function

	bases map[string]string
}

var primitiveKinds = map[string]Kind{"Int": KindInt, "Float": KindFloat, "Str": KindStr, "Bool": KindBool}

// ParseSchema parses .amn text without validating it against SPEC.md §5.8, which LoadSchema does. It returns
// schema_parse for text that does not match the grammar.
func ParseSchema(text string) (*Schema, error) {
	inst, err := core.Acquire()
	if err != nil {
		return nil, err
	}
	defer core.Release(inst)
	r, e, err := inst.ParseSchema(text)
	if err := result(e, err); err != nil {
		return nil, err
	}
	s, ok := decodeSchema(&r)
	if !ok {
		return nil, core.ErrFailed
	}
	return s, nil
}

func decodeType(r *core.Reader) (text string, elements []string, optional bool) {
	switch r.U8() {
	case 'n':
		text = r.Str()
	case 'l':
		n := r.Len()
		elements = make([]string, 0, n)
		for k := 0; k < n && !r.Err(); k++ {
			t, _, opt := decodeType(r)
			if opt {
				t += "?"
			}
			elements = append(elements, t)
		}
		text = "List[" + strings.Join(elements, "|") + "]"
	default:
		r.Value()
	}
	return text, elements, r.U8() == 1
}

func decodeField(r *core.Reader) Field {
	f := Field{Name: r.Str()}
	f.TypeName, f.ElementTypes, f.Optional = decodeType(r)
	switch k, ok := primitiveKinds[f.TypeName]; {
	case ok:
		f.Kind = k
	case f.ElementTypes != nil:
		f.Kind = KindList
	default:
		f.Kind = KindCustom
	}
	n := r.Len()
	f.Constraints = make(map[string]any, n)
	for k := 0; k < n && !r.Err(); k++ {
		key := r.Str()
		f.Constraints[key] = r.Value()
		f.order = append(f.order, key)
	}
	return f
}

func decodeSchema(r *core.Reader) (*Schema, bool) {
	s := &Schema{}
	n := r.Len()
	for k := 0; k < n && !r.Err(); k++ {
		switch r.U8() {
		case 'f':
			s.Fields = append(s.Fields, decodeField(r))
		case 's':
			st := Struct{Name: r.Str()}
			for m := r.Len(); m > 0 && !r.Err(); m-- {
				st.Fields = append(st.Fields, decodeField(r))
			}
			s.Structs = append(s.Structs, st)
		case 'u':
			fn := Function{Name: r.Str()}
			for m := r.Len(); m > 0 && !r.Err(); m-- {
				p := Param{Name: r.Str()}
				p.TypeName, _, p.Optional = decodeType(r)
				fn.Params = append(fn.Params, p)
			}
			fn.ReturnType, _, fn.ReturnOptional = decodeType(r)
			s.Functions = append(s.Functions, fn)
		default:
			return nil, false
		}
	}
	return s, !r.Err()
}

// Lookup returns the field at a dotted path, or nil. It follows the path one name at a time through struct fields,
// reading the slices each time, so each step scans the struct declarations and that struct's fields: the time grows
// with the path and the schema's size, not exponentially with its depth as an index of every path would. A path that
// enters the same struct twice finds nothing.
func (s *Schema) Lookup(path string) *Field {
	name, rest, more := strings.Cut(path, ".")
	found := findField(s.Fields, name)
	var entered []string
	for more && found != nil {
		st := s.structNamed(found.TypeName)
		if st == nil {
			return nil
		}
		for _, e := range entered {
			if e == st.Name {
				return nil
			}
		}
		entered = append(entered, st.Name)
		name, rest, more = strings.Cut(rest, ".")
		found = findField(st.Fields, name)
	}
	return found
}

func findField(fields []Field, name string) *Field {
	for i := range fields {
		if fields[i].Name == name {
			return &fields[i]
		}
	}
	return nil
}

func (s *Schema) structNamed(name string) *Struct {
	for i := range s.Structs {
		if s.Structs[i].Name == name {
			return &s.Structs[i]
		}
	}
	return nil
}

// LookupFunction returns the declared function, or nil.
func (s *Schema) LookupFunction(name string) *Function {
	for i := range s.Functions {
		if s.Functions[i].Name == name {
			return &s.Functions[i]
		}
	}
	return nil
}

// IsStruct reports whether name is a declared struct.
func (s *Schema) IsStruct(name string) bool { return s.structNamed(name) != nil }

var (
	nameText = regexp.MustCompile(`^[A-Za-z_][A-Za-z0-9_]*$`)
	nameAt   = regexp.MustCompile(`^[A-Za-z_][A-Za-z0-9_]*`)
	keywords = map[string]bool{"and": true, "contains": true, "false": true, "in": true, "not": true, "or": true, "true": true}
)

// maxNesting is how deeply the core lets list types and list literals nest in schema text.
const maxNesting = 64

// isIdentifier reports whether text is an identifier of the schema grammar: a name that is not a reserved word
// (SPEC.md §4.3).
func isIdentifier(text string) bool {
	return nameText.MatchString(text) && !keywords[strings.ToLower(text)] && text != "struct" && text != "List"
}

// typeEnd returns where a type that starts at i ends, or -1 when there is none. A list element may end with "?".
func typeEnd(s string, i, depth int, element bool) int {
	name := nameAt.FindString(s[i:])
	if name == "" {
		return -1
	}
	i += len(name)
	if name == "List" {
		if depth >= maxNesting || i >= len(s) || s[i] != '[' {
			return -1
		}
		for {
			i = typeEnd(s, spaces(s, i+1), depth+1, true)
			if i < 0 {
				return -1
			}
			i = spaces(s, i)
			if i >= len(s) || s[i] != '|' {
				break
			}
		}
		if i >= len(s) || s[i] != ']' {
			return -1
		}
		i++
	} else if !isIdentifier(name) {
		return -1
	}
	if element && i < len(s) && s[i] == '?' {
		i++
	}
	return i
}

func spaces(s string, i int) int {
	for i < len(s) && (s[i] == ' ' || s[i] == '\t') {
		i++
	}
	return i
}

func unwritable(what string, value any, where string) *Error {
	return newError(CodeSchemaValidation, "%s %s cannot be written as schema text%s", what, strconv.Quote(strings.TrimSpace(sprint(value))), where)
}

func sprint(v any) string {
	if s, ok := v.(string); ok {
		return s
	}
	return fmt.Sprint(v)
}

func checkName(s string) error {
	if !isIdentifier(s) {
		return unwritable("the name", s, "")
	}
	return nil
}

// checkType checks type text against the grammar's type rule without a trailing "?", which is written from the
// declaration's optional flag.
func checkType(s string) error {
	if typeEnd(s, 0, 0, false) != len(s) {
		return unwritable("the type", s, "")
	}
	return nil
}

var (
	bounds   = map[string]bool{"min": true, "max": true, "exclusiveMin": true, "exclusiveMax": true}
	literals = map[string]bool{"oneOf": true, "const": true}
	counts   = map[string]bool{"minLength": true, "maxLength": true, "exactLength": true, "minItems": true, "maxItems": true}
)

// place is where a constraint value goes: its key, and the base type of its field, "" when that is not known.
type place struct{ key, base string }

// floatAllowed reports whether a float literal can stand where a constraint value goes (SPEC.md §5.6): in a bound,
// whatever the field's type; in oneOf or const of a Float field, or of a custom type whose base type is not known;
// and nowhere else, so never in a length or item count, which takes a non-negative Int.
func (p place) floatAllowed() bool {
	return bounds[p.key] || (literals[p.key] && (p.base == "Float" || p.base == ""))
}

// floatText writes a float literal as schema text does: digits, a point, and digits, with no exponent.
func floatText(f float64) string {
	s := strconv.FormatFloat(f, 'f', -1, 64)
	if !strings.Contains(s, ".") {
		s += ".0"
	}
	return s
}

// numberText writes a number so that it reads back as the same number (SPEC.md §5.6). A float64 is written as a
// float literal where one can stand, and otherwise as an integer literal when it is an integer in the Int range. An
// integer is written as an integer literal when it is in the Int range, and a length or item count must not be
// negative; a larger integer is written as an exact float literal where one can stand.
func numberText(v reflect.Value, p place) (string, error) {
	fail := func() (string, error) { return "", unwritable("the number", v.Interface(), " in "+p.key) }
	var n big.Int
	switch v.Kind() {
	case reflect.Float32, reflect.Float64:
		f := v.Float()
		if math.IsNaN(f) || math.IsInf(f, 0) {
			return fail()
		}
		if p.floatAllowed() {
			return floatText(f), nil
		}
		if f != math.Trunc(f) {
			return fail()
		}
		big.NewFloat(f).Int(&n)
	case reflect.Int, reflect.Int8, reflect.Int16, reflect.Int32, reflect.Int64:
		n.SetInt64(v.Int())
	default:
		n.SetUint64(v.Uint())
	}
	if counts[p.key] && n.Sign() < 0 {
		return fail()
	}
	if n.IsInt64() {
		return n.String(), nil
	}
	if f, acc := new(big.Float).SetInt(&n).Float64(); p.floatAllowed() && acc == big.Exact && !math.IsInf(f, 0) {
		return n.String() + ".0", nil
	}
	return fail()
}

func stringText(s string) (string, error) {
	ok := utf8.ValidString(s)
	for _, r := range s {
		if r == '\'' || (r < 0x20 && r != '\t') || (r >= 0x7f && r <= 0x9f) {
			ok = false
		}
	}
	if !ok {
		return "", unwritable("the string", s, "")
	}
	return "'" + s + "'", nil
}

func valueText(v any, p place) (string, error) { return valueTextAt(v, p, 0) }

func valueTextAt(v any, p place, depth int) (string, error) {
	rv := reflect.ValueOf(v)
	switch rv.Kind() {
	case reflect.Bool:
		return strconv.FormatBool(rv.Bool()), nil
	case reflect.Int, reflect.Int8, reflect.Int16, reflect.Int32, reflect.Int64,
		reflect.Uint, reflect.Uint8, reflect.Uint16, reflect.Uint32, reflect.Uint64, reflect.Uintptr,
		reflect.Float32, reflect.Float64:
		return numberText(rv, p)
	case reflect.String:
		return stringText(rv.String())
	case reflect.Slice, reflect.Array:
		if depth >= maxNesting {
			return "", unwritable("the list", v, " in "+p.key)
		}
		parts := make([]string, rv.Len())
		for k := range parts {
			t, err := valueTextAt(rv.Index(k).Interface(), p, depth+1)
			if err != nil {
				return "", err
			}
			parts[k] = t
		}
		return "[" + strings.Join(parts, ", ") + "]", nil
	}
	return "", unwritable("the value", v, " in "+p.key)
}

// base returns a field type's base type: the type itself for a primitive, List for a list, and a custom type's base
// type when the schema knows it.
func (s *Schema) base(typeName string) string {
	if _, ok := primitiveKinds[typeName]; ok {
		return typeName
	}
	if strings.HasPrefix(typeName, "List[") {
		return "List"
	}
	if b, ok := s.bases[typeName]; ok {
		return b
	}
	for _, t := range builtinTypes {
		if t == typeName {
			return "Str"
		}
	}
	return ""
}

func (s *Schema) fieldText(f *Field) (string, error) {
	if err := checkName(f.Name); err != nil {
		return "", err
	}
	if err := checkType(f.TypeName); err != nil {
		return "", err
	}
	out := f.Name + ": " + f.TypeName
	if f.Optional {
		out += "?"
	}
	keys := make([]string, 0, len(f.Constraints))
	seen := make(map[string]bool, len(f.Constraints))
	for _, k := range f.order {
		if _, ok := f.Constraints[k]; ok && !seen[k] {
			keys, seen[k] = append(keys, k), true
		}
	}
	var rest []string
	for k := range f.Constraints {
		if !seen[k] {
			rest = append(rest, k)
		}
	}
	sort.Strings(rest)
	keys = append(keys, rest...)
	if len(keys) == 0 {
		return out, nil
	}
	parts := make([]string, len(keys))
	for i, k := range keys {
		if err := checkName(k); err != nil {
			return "", err
		}
		t, err := valueText(f.Constraints[k], place{key: k, base: s.base(f.TypeName)})
		if err != nil {
			return "", err
		}
		parts[i] = k + ": " + t
	}
	return out + " {" + strings.Join(parts, ", ") + "}", nil
}

// Export writes the schema as .amn text (SPEC.md §5.10): structs, then fields, then functions, one per line, from
// what the slices hold. Constraints come in the order the schema wrote them, then any added ones by key. It returns
// schema_validation for anything schema text cannot say, such as a name that is not a name or is a reserved word, a
// type that is not a type, a string with a quote in it, or a number no literal can hold where it is, instead of
// text that means something else or does not parse. It parses what it writes, as ParseSchema does, to make sure.
func (s *Schema) Export() (string, error) {
	text, err := s.write()
	if err != nil {
		return "", err
	}
	if _, err := ParseSchema(text); err != nil {
		var ae *Error
		if errors.As(err, &ae) {
			return "", newError(CodeSchemaValidation, "the schema cannot be written as schema text: %s", ae.Message)
		}
		return "", err
	}
	return text, nil
}

func (s *Schema) write() (string, error) {
	lines := make([]string, 0, len(s.Structs)+len(s.Fields)+len(s.Functions))
	for i := range s.Structs {
		st := &s.Structs[i]
		if err := checkName(st.Name); err != nil {
			return "", err
		}
		parts := make([]string, len(st.Fields))
		for k := range st.Fields {
			t, err := s.fieldText(&st.Fields[k])
			if err != nil {
				return "", err
			}
			parts[k] = t
		}
		lines = append(lines, "struct "+st.Name+" { "+strings.Join(parts, ", ")+" }")
	}
	for i := range s.Fields {
		t, err := s.fieldText(&s.Fields[i])
		if err != nil {
			return "", err
		}
		lines = append(lines, t)
	}
	for _, fn := range s.Functions {
		if err := checkName(fn.Name); err != nil {
			return "", err
		}
		params := make([]string, len(fn.Params))
		for k, p := range fn.Params {
			if err := checkName(p.Name); err != nil {
				return "", err
			}
			if err := checkType(p.TypeName); err != nil {
				return "", err
			}
			params[k] = p.Name + ": " + p.TypeName
			if p.Optional {
				params[k] += "?"
			}
		}
		if err := checkType(fn.ReturnType); err != nil {
			return "", err
		}
		line := fn.Name + ": (" + strings.Join(params, ", ") + ") -> " + fn.ReturnType
		if fn.ReturnOptional {
			line += "?"
		}
		lines = append(lines, line)
	}
	return strings.Join(lines, "\n"), nil
}
