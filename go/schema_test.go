package amino_test

import (
	"fmt"
	"math"
	"strings"
	"testing"
	"time"

	amino "github.com/raiderrobert/amino/go"
)

func TestSchemaExportMatchesTheEngine(t *testing.T) {
	src := "struct P { a: Int {min: 0}, b: Str? }\nx: Float {oneOf: [1.5, 2.0, 3], exclusiveMax: 10}\ncode: Str {pattern: 'a{2}', maxLength: 4}\ntags: List[Int?|Str] {maxItems: 3, unique: true}\np: P?\nf: (a: Int, b: List[Str]?) -> Float?"
	e := mustEngine(t, src)
	got, err := e.Schema().Export()
	if err != nil || got != e.ExportSchema() {
		t.Fatalf("export:\n%s\nengine:\n%s\n%v", got, e.ExportSchema(), err)
	}
	x := e.Schema().Lookup("x")
	if x.Constraints["oneOf"].([]any)[1] != 2.0 || x.Constraints["oneOf"].([]any)[2] != int64(3) {
		t.Fatalf("literal kinds: %#v", x.Constraints["oneOf"])
	}
	if fn := e.Schema().LookupFunction("f"); !fn.ReturnOptional || fn.Params[1].TypeName != "List[Str]" || !fn.Params[1].Optional {
		t.Fatalf("function: %+v", fn)
	}
	if tags := e.Schema().Lookup("tags"); tags.Kind != amino.KindList || strings.Join(tags.ElementTypes, ",") != "Int?,Str" {
		t.Fatalf("list: %+v", tags)
	}
}

func TestEditingTheEngineSchemaChangesNothingElse(t *testing.T) {
	e := mustEngine(t, "x: Int {oneOf: [1, 2]}", amino.WithDecisionsMode("strict"))
	s := e.Schema()
	s.Fields[0].Constraints["oneOf"] = []any{int64(1)}
	s.Fields = append(s.Fields, amino.Field{Name: "y", Kind: amino.KindInt, TypeName: "Int"})
	if e.ExportSchema() != "x: Int {oneOf: [1, 2]}" {
		t.Fatalf("export followed the edit: %s", e.ExportSchema())
	}
	r, err := e.Eval([]amino.Rule{{ID: "r", Expr: "x = 2"}}, map[string]any{"x": 2}, nil)
	if err != nil || len(r.Matched) != 1 {
		t.Fatalf("evaluation followed the edit: %+v %v", r, err)
	}
	if got, err := s.Export(); err != nil || got != "x: Int {oneOf: [1]}\ny: Int" {
		t.Fatalf("schema export: %q %v", got, err)
	}
}

func TestSchemaExportWritesWhatReadsBackTheSame(t *testing.T) {
	s, err := amino.ParseSchema("x: Float {oneOf: [1000000000000000128.0, 2.0]}\nn: Int {oneOf: [1], max: 5}\nname: Str {maxLength: 3}\np: price {min: 1}")
	if err != nil {
		t.Fatal(err)
	}
	x := s.Lookup("x")
	x.Constraints["oneOf"] = append(x.Constraints["oneOf"].([]any)[:1], int64(3), uint64(1)<<63)
	s.Lookup("n").Constraints["max"] = uint64(1) << 63
	s.Lookup("p").Constraints["min"] = 2.5
	s.Lookup("name").Constraints["exactLength"] = 2.0
	got, err := s.Export()
	want := "x: Float {oneOf: [1000000000000000100.0, 3, 9223372036854775808.0]}\nn: Int {oneOf: [1], max: 9223372036854775808.0}\nname: Str {maxLength: 3, exactLength: 2}\np: price {min: 2.5}"
	if err != nil || got != want {
		t.Fatalf("export:\n%s\nwant:\n%s\n%v", got, want, err)
	}
	e := mustEngine(t, got, amino.WithType("price", "Float", func(any) bool { return true }), amino.WithDecisionsMode("strict"))
	r, err := e.Eval([]amino.Rule{{ID: "r", Expr: "x > 0.0"}}, map[string]any{"x": 1000000000000000128.0, "n": 1, "name": "ab", "p": 3}, nil)
	if err != nil || len(r.Matched) != 1 {
		t.Fatalf("reload: %+v %v", r, err)
	}
	refused := map[string]func(s *amino.Schema){
		"a uint64 past Int in an Int oneOf": func(s *amino.Schema) { s.Lookup("n").Constraints["oneOf"] = []any{uint64(1) << 63} },
		"a fraction in an Int oneOf":        func(s *amino.Schema) { s.Lookup("n").Constraints["oneOf"] = []any{1.5} },
		"an integer past Int in a length":   func(s *amino.Schema) { s.Lookup("name").Constraints["maxLength"] = uint64(1) << 63 },
		"a fraction in a length":            func(s *amino.Schema) { s.Lookup("name").Constraints["maxLength"] = 2.5 },
		"a negative length":                 func(s *amino.Schema) { s.Lookup("name").Constraints["minLength"] = -1 },
		"a uint64 no float holds":           func(s *amino.Schema) { s.Lookup("x").Constraints["oneOf"] = []any{uint64(1)<<63 + 1} },
		"NaN":                               func(s *amino.Schema) { s.Lookup("x").Constraints["min"] = math.NaN() },
		"an infinity":                       func(s *amino.Schema) { s.Lookup("x").Constraints["min"] = math.Inf(1) },
		"a quote":                           func(s *amino.Schema) { s.Lookup("name").Constraints["oneOf"] = []any{"it's"} },
		"a line break":                      func(s *amino.Schema) { s.Lookup("name").Constraints["oneOf"] = []any{"a\nb"} },
		"invalid UTF-8":                     func(s *amino.Schema) { s.Lookup("name").Constraints["oneOf"] = []any{"a\xff"} },
		"a map":                             func(s *amino.Schema) { s.Lookup("name").Constraints["oneOf"] = map[string]any{} },
		"a field name":                      func(s *amino.Schema) { s.Fields[0].Name = "x: Int\ny" },
		"a constraint key":                  func(s *amino.Schema) { s.Lookup("n").Constraints["min: 1, max"] = 2 },
		"a type":                            func(s *amino.Schema) { s.Fields[0].TypeName = "Int {min: 1}" },
		"a function name": func(s *amino.Schema) {
			s.Functions = append(s.Functions, amino.Function{Name: "f g", ReturnType: "Int"})
		},
		"a parameter type": func(s *amino.Schema) {
			s.Functions = append(s.Functions, amino.Function{Name: "f", Params: []amino.Param{{Name: "a", TypeName: "Int)"}}, ReturnType: "Int"})
		},
	}
	for what, edit := range refused {
		s, err := amino.ParseSchema("x: Float\nn: Int\nname: Str")
		if err != nil {
			t.Fatal(err)
		}
		edit(s)
		if _, err := s.Export(); code(err) != amino.CodeSchemaValidation {
			t.Errorf("%s: %v", what, err)
		}
	}
}

func TestLookupTakesTimeLinearInThePath(t *testing.T) {
	const depth = 24
	lines := []string{"struct S0 { v: Int }"}
	for i := 1; i <= depth; i++ {
		lines = append(lines, fmt.Sprintf("struct S%d { a: S%d?, b: S%d? }", i, i-1, i-1))
	}
	lines = append(lines, fmt.Sprintf("root: S%d?", depth), "x: Int")
	start := time.Now()
	e := mustEngine(t, strings.Join(lines, "\n"))
	if f := e.Schema().Lookup("root" + strings.Repeat(".b", depth) + ".v"); f == nil || f.TypeName != "Int" {
		t.Fatalf("lookup: %+v", f)
	}
	if f := e.Schema().Lookup("root" + strings.Repeat(".a", depth) + ".w"); f != nil {
		t.Fatalf("lookup of a missing field: %+v", f)
	}
	x, err := e.Parse("x = 1")
	if err != nil || x.Schema().Lookup("root.a.a.v") != nil || x.Schema().Lookup("root.a.a") == nil {
		t.Fatalf("parse: %v", err)
	}
	if took := time.Since(start); took > time.Second {
		t.Fatalf("took %v", took)
	}
	cyclic, err := amino.ParseSchema("struct A { b: B? }\nstruct B { a: A?, n: Int }\nr: A")
	if err != nil {
		t.Fatal(err)
	}
	if cyclic.Lookup("r.b.a").TypeName != "A" || cyclic.Lookup("r.b.n").TypeName != "Int" || cyclic.Lookup("r.b.a.b") != nil || cyclic.Lookup("r.n") != nil {
		t.Fatal("cyclic lookup")
	}
}
