package amino_test

import (
	"encoding/json"
	"fmt"
	"path/filepath"
	"strings"
	"testing"

	amino "github.com/raiderrobert/amino/go"
	"github.com/raiderrobert/amino/go/internal/core"
)

// The checks in ../tests/hosts keep the Python, npm, and Go packages alike where SPEC.md leaves behavior to hosts.

const hostChecks = "../tests/hosts"

type registrationOperator struct {
	Symbol        string   `json:"symbol"`
	Keyword       string   `json:"keyword"`
	Kind          string   `json:"kind"`
	BindingPower  int      `json:"binding_power"`
	Associativity string   `json:"associativity"`
	InputTypes    []string `json:"input_types"`
	ReturnType    string   `json:"return_type"`
}

func TestHostRegistration(t *testing.T) {
	var f struct {
		Schema string `json:"schema"`
		Cases  []struct {
			Name      string                 `json:"name"`
			Operators []registrationOperator `json:"operators"`
			Types     []struct {
				Name string `json:"name"`
				Base string `json:"base"`
			} `json:"types"`
			Functions  []string `json:"functions"`
			Parse      string   `json:"parse"`
			Error      string   `json:"error"`
			Type       string   `json:"type"`
			ParseError string   `json:"parse_error"`
		} `json:"cases"`
	}
	loadJSON(t, filepath.Join(hostChecks, "registration.json"), &f)
	for _, c := range f.Cases {
		t.Run(c.Name, func(t *testing.T) {
			var opts []amino.Option
			for _, d := range c.Types {
				opts = append(opts, amino.WithType(d.Name, d.Base, func(any) bool { return true }))
			}
			for _, d := range c.Operators {
				opts = append(opts, amino.WithOperator(amino.OperatorDef{
					Symbol: d.Symbol, Keyword: d.Keyword, Kind: d.Kind, BindingPower: d.BindingPower,
					Associativity: d.Associativity, InputTypes: d.InputTypes, ReturnType: d.ReturnType,
					Fn: func(args ...any) (any, error) { return true, nil },
				}))
			}
			for _, name := range c.Functions {
				opts = append(opts, amino.WithFunction(name, func(args ...any) (any, error) { return int64(1), nil }))
			}
			e, err := amino.LoadSchema(f.Schema, opts...)
			if c.Error != "" || err != nil {
				if got := code(err); string(got) != c.Error {
					t.Fatalf("expected %q, got %v", c.Error, err)
				}
				return
			}
			if c.Parse == "" {
				return
			}
			x, err := e.Parse(c.Parse)
			if c.ParseError != "" {
				if got := code(err); string(got) != c.ParseError {
					t.Fatalf("parse: expected %q, got %v", c.ParseError, err)
				}
				return
			}
			if err != nil || x.Type != c.Type {
				t.Fatalf("parse: expected type %q, got %v %v", c.Type, x, err)
			}
		})
	}
}

// jsonValue turns a value read with UseNumber into the Go value a program would set: an int64 or uint64 for an
// integer, a float64 otherwise.
func jsonValue(v any) any {
	switch x := v.(type) {
	case json.Number:
		if i, err := x.Int64(); err == nil {
			return i
		}
		var u uint64
		if err := json.Unmarshal([]byte(x), &u); err == nil {
			return u
		}
		f, _ := x.Float64()
		return f
	case []any:
		out := make([]any, len(x))
		for i, e := range x {
			out[i] = jsonValue(e)
		}
		return out
	case map[string]any:
		out := make(map[string]any, len(x))
		for k, e := range x {
			out[k] = jsonValue(e)
		}
		return out
	}
	return v
}

func TestHostExport(t *testing.T) {
	var f struct {
		Cases []struct {
			Name   string `json:"name"`
			Schema string `json:"schema"`
			Edits  []struct {
				Field      string          `json:"field"`
				Struct     string          `json:"struct"`
				Function   string          `json:"function"`
				Param      string          `json:"param"`
				Name       *string         `json:"name"`
				Type       *string         `json:"type"`
				Result     *string         `json:"result"`
				Constraint string          `json:"constraint"`
				Value      json.RawMessage `json:"value"`
				Remove     string          `json:"remove"`
			} `json:"edits"`
			Export string `json:"export"`
			Error  string `json:"error"`
		} `json:"cases"`
	}
	loadJSON(t, filepath.Join(hostChecks, "export.json"), &f)
	for _, c := range f.Cases {
		t.Run(c.Name, func(t *testing.T) {
			s, err := amino.ParseSchema(c.Schema)
			if err != nil {
				t.Fatal(err)
			}
			for _, e := range c.Edits {
				switch {
				case e.Field != "":
					fields := s.Fields
					name := e.Field
					if st, field, ok := strings.Cut(e.Field, "."); ok {
						for i := range s.Structs {
							if s.Structs[i].Name == st {
								fields = s.Structs[i].Fields
							}
						}
						name = field
					}
					var target *amino.Field
					for i := range fields {
						if fields[i].Name == name {
							target = &fields[i]
						}
					}
					if target == nil {
						t.Fatalf("no field %s", e.Field)
					}
					if e.Name != nil {
						target.Name = *e.Name
					}
					if e.Type != nil {
						target.TypeName = *e.Type
					}
					if e.Constraint != "" {
						var v any
						dec := json.NewDecoder(strings.NewReader(string(e.Value)))
						dec.UseNumber()
						if err := dec.Decode(&v); err != nil {
							t.Fatal(err)
						}
						target.Constraints[e.Constraint] = jsonValue(v)
					}
					if e.Remove != "" {
						delete(target.Constraints, e.Remove)
					}
				case e.Struct != "":
					for i := range s.Structs {
						if s.Structs[i].Name == e.Struct && e.Name != nil {
							s.Structs[i].Name = *e.Name
						}
					}
				case e.Function != "":
					fn := s.LookupFunction(e.Function)
					switch {
					case e.Param != "":
						for i := range fn.Params {
							if fn.Params[i].Name == e.Param {
								fn.Params[i].Name = *e.Name
							}
						}
					case e.Result != nil:
						fn.ReturnType = *e.Result
					case e.Name != nil:
						fn.Name = *e.Name
					}
				}
			}
			got, err := s.Export()
			if c.Error != "" {
				if string(code(err)) != c.Error {
					t.Fatalf("expected %q, got %q %v", c.Error, got, err)
				}
				return
			}
			if err != nil || got != c.Export {
				t.Fatalf("export:\n%s\nwant:\n%s\n%v", got, c.Export, err)
			}
		})
	}
}

// operatorLevels registers n custom infix operators, each at a binding power of its own.
func operatorLevels(n, depth int) []amino.Option {
	opts := []amino.Option{amino.WithMaxDepth(depth), amino.WithMaxLength(1_000_000)}
	for i := 0; i < n; i++ {
		opts = append(opts, amino.WithOperator(amino.OperatorDef{
			Keyword: fmt.Sprintf("op%d", i), BindingPower: 50 + i, Associativity: "left",
			InputTypes: []string{"Int", "Int"}, ReturnType: "Int",
			Fn: func(args ...any) (any, error) { return args[0], nil },
		}))
	}
	return append(opts, amino.WithFunction("f", func(args ...any) (any, error) { return args[0], nil }))
}

// deepestDepth is the largest maximum depth, up to 250, that an engine with n custom operator levels may have here.
func deepestDepth(n int) int {
	lo, hi := 0, 250
	for lo < hi {
		mid := (lo + hi + 1) / 2
		if _, err := amino.LoadSchema("a: Int\nf: (n: Int) -> Int", operatorLevels(n, mid)...); err == nil {
			lo = mid
		} else {
			hi = mid - 1
		}
	}
	return lo
}

// TestEveryAllowedNestingRuns checks SPEC.md §6.6 and the stack: an engine whose operators have at most 8 distinct
// binding powers supports the default maximum depth; any operator set the package accepts supports it too, and a
// larger one is refused at every depth; the most deeply nested expressions run at the deepest maximum depth allowed
// rather than overflowing the stack; and a maximum depth one deeper is refused with config.
func TestEveryAllowedNestingRuns(t *testing.T) {
	interpreted, err := core.Interpreted()
	if err != nil {
		t.Fatal(err)
	}
	for _, n := range []int{0, 3, 4, 8, 15, 30} {
		depth := deepestDepth(n)
		switch {
		case n == 0 && !interpreted && depth != 250:
			t.Fatalf("the standard operators allow a maximum depth of only %d", depth)
		case 4+n <= 8 && depth < 100:
			t.Fatalf("%d distinct binding powers allow a maximum depth of only %d", 4+n, depth)
		case depth != 0 && depth < 100:
			t.Fatalf("%d distinct binding powers are accepted with a maximum depth of only %d", 4+n, depth)
		}
		if depth == 0 {
			if _, err := amino.LoadSchema("a: Int", operatorLevels(n, 1)...); code(err) != amino.CodeConfig {
				t.Fatalf("%d levels at depth 1: %v", n, err)
			}
			continue
		}
		if depth < 250 {
			if _, err := amino.LoadSchema("a: Int", operatorLevels(n, depth+1)...); code(err) != amino.CodeConfig {
				t.Fatalf("%d levels at depth %d: %v", n, depth+1, err)
			}
		}
		e := mustEngine(t, "a: Int\nf: (n: Int) -> Int", operatorLevels(n, depth)...)
		head := ""
		for i := 0; i < n; i++ {
			head += fmt.Sprintf("a op%d ", i)
		}
		shapes := map[string]string{
			"groups":           strings.Repeat("(", depth) + "a" + strings.Repeat(")", depth) + " > 0",
			"calls":            strings.Repeat("f(", depth) + "a" + strings.Repeat(")", depth) + " > 0",
			"operators":        strings.Repeat(head+"(", depth) + "a" + strings.Repeat(")", depth) + " > 0",
			"logic":            strings.Repeat("a > 0 or "+head+"a > 0 and (", depth) + "a > 0" + strings.Repeat(")", depth),
			"prefix operators": strings.Repeat("not ", depth) + "a > 0",
		}
		for name, text := range shapes {
			r, err := e.Eval([]amino.Rule{{ID: "r", Expr: text}}, map[string]any{"a": 1}, nil)
			if err != nil || r.Matched == nil {
				t.Fatalf("%d levels at depth %d, %s: %+v %v", n, depth, name, r, err)
			}
		}
		mistyped := strings.Repeat("a > 0 or a > 0 and "+head+"a = (", depth) + "a" + strings.Repeat(")", depth)
		if _, err := e.Parse(mistyped); code(err) != amino.CodeTypeMismatch {
			t.Fatalf("%d levels at depth %d, mistyped: %v", n, depth, err)
		}
	}
}
