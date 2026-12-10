package amino_test

import (
	"errors"
	"fmt"
	"runtime"
	"sync"
	"testing"
	"time"

	amino "github.com/raiderrobert/amino/go"
	"github.com/raiderrobert/amino/go/backend"
	"github.com/raiderrobert/amino/go/internal/core"
)

func TestCollectedRuleSetsAreFreedWhereTheyWereUsed(t *testing.T) {
	e := mustEngine(t, "n: Int\nslow: (n: Int) -> Bool", amino.WithFunction("slow", func(args ...any) (any, error) {
		time.Sleep(20 * time.Millisecond)
		return true, nil
	}))
	var wg sync.WaitGroup
	for g := 0; g < 8; g++ {
		wg.Add(1)
		go func() {
			defer wg.Done()
			if _, err := e.Eval([]amino.Rule{{ID: "r", Expr: "slow(n)"}}, map[string]any{"n": 1}, nil); err != nil {
				t.Error(err)
			}
		}()
	}
	wg.Wait()
	if _, _, _, live := core.Stats(); live < 4 {
		t.Fatalf("the burst left %d instances", live)
	}
	for i := 0; i < 200; i++ {
		if _, err := e.Eval([]amino.Rule{{ID: "r", Expr: fmt.Sprintf("n > %d", i)}}, map[string]any{"n": 1}, nil); err != nil {
			t.Fatal(err)
		}
	}
	deadline := time.Now().Add(10 * time.Second)
	for {
		runtime.GC()
		_, rules, pending, _ := core.Stats()
		if rules <= 2 && pending == 0 {
			break
		}
		if time.Now().After(deadline) {
			t.Fatalf("idle instances still hold %d rule sets and %d notices", rules, pending)
		}
		time.Sleep(20 * time.Millisecond)
	}
	runtime.KeepAlive(e)
}

func TestTreeOperatorDefinitionsBelongToTheirNode(t *testing.T) {
	near := amino.OperatorDef{Keyword: "near", BindingPower: 40, InputTypes: []string{"Int", "Int"}, Fn: func(args ...any) (any, error) { return true, nil }}
	a := mustEngine(t, "x: Int", amino.WithOperator(near))
	b := mustEngine(t, "x: Int")
	xa, err := a.Parse("x = 1 and x near 2")
	if err != nil {
		t.Fatal(err)
	}
	for _, n := range []amino.Node{xa.Root.(*amino.Binary).Left, xa.Root.(*amino.Binary).Right} {
		def := n.(*amino.Binary).Def
		def.Custom = !def.Custom
		def.InputTypes[0] = "Str"
		def.BindingPower = 1
	}
	again, err := a.Parse("x = 1 and x near 2")
	if err != nil {
		t.Fatal(err)
	}
	eq, custom := again.Root.(*amino.Binary).Left.(*amino.Binary).Def, again.Root.(*amino.Binary).Right.(*amino.Binary).Def
	if eq.Custom || eq.InputTypes[0] != "*" || eq.BindingPower != 40 || !custom.Custom || custom.InputTypes[0] != "Int" || custom.BindingPower != 40 {
		t.Fatalf("a changed definition reached another tree: %+v %+v", eq, custom)
	}
	if near.InputTypes[0] != "Int" {
		t.Fatalf("the registered definition changed: %+v", near)
	}
	xb, err := b.Parse("x = 1")
	if err != nil {
		t.Fatal(err)
	}
	if def := xb.Root.(*amino.Binary).Def; def.Custom || def.InputTypes[0] != "*" {
		t.Fatalf("another engine's tree changed: %+v", def)
	}
	if _, err := (backend.Postgres{}).Compile(xb); err != nil {
		t.Fatalf("compile: %v", err)
	}
}

func TestExportRefusesTextThatDoesNotParse(t *testing.T) {
	edits := map[string]func(s *amino.Schema){
		"a field named AND":       func(s *amino.Schema) { s.Fields[0].Name = "AND" },
		"a field named in":        func(s *amino.Schema) { s.Fields[0].Name = "in" },
		"a field named struct":    func(s *amino.Schema) { s.Fields[0].Name = "struct" },
		"a struct named not":      func(s *amino.Schema) { s.Structs[0].Name = "not" },
		"a parameter named or":    func(s *amino.Schema) { s.Functions[0].Params[0].Name = "or" },
		"a list type with a hole": func(s *amino.Schema) { s.Fields[0].TypeName = "List[Int|]" },
		"an empty list type":      func(s *amino.Schema) { s.Fields[0].TypeName = "List[]" },
		"two list types":          func(s *amino.Schema) { s.Fields[0].TypeName = "List[Int]|[Str]" },
		"a result named List":     func(s *amino.Schema) { s.Functions[0].ReturnType = "List" },
	}
	for what, edit := range edits {
		s, err := amino.ParseSchema("struct P { a: Int }\nx: Int\nf: (a: Int) -> Int")
		if err != nil {
			t.Fatal(err)
		}
		edit(s)
		if _, err := s.Export(); code(err) != amino.CodeSchemaValidation {
			t.Errorf("%s: %v", what, err)
		}
	}
}

func TestStrictValidationStopsAtTheFirstRejectedRecord(t *testing.T) {
	var calls []int64
	var seen []string
	e := mustEngine(t, "n: Int\nc: code\nf: (n: Int) -> Bool\nboom: (n: Int) -> Bool",
		amino.WithDecisionsMode("strict"),
		amino.WithType("code", "Str", func(v any) bool { seen = append(seen, v.(string)); return true }),
		amino.WithFunction("f", func(args ...any) (any, error) { calls = append(calls, args[0].(int64)); return true, nil }),
		amino.WithFunction("boom", func(args ...any) (any, error) { panic("a callback after the rejected record ran") }),
	)
	rules, err := e.Compile([]amino.Rule{{ID: "r", Expr: "f(n)"}}, nil)
	if err != nil {
		t.Fatal(err)
	}
	_, err = rules.Eval([]map[string]any{{"n": 1, "c": "first"}, {"n": "bad", "c": "second"}, {"n": 3, "c": "third"}})
	var ae *amino.Error
	if !errors.As(err, &ae) || ae.Code != amino.CodeRecordValidation || ae.Field != "n" {
		t.Fatalf("strict: %v", err)
	}
	if len(calls) != 1 || calls[0] != 1 {
		t.Fatalf("functions ran for %v", calls)
	}
	for _, v := range seen {
		if v == "third" {
			t.Fatalf("the validator ran for a record after the rejected one: %v", seen)
		}
	}
	booms, err := e.Compile([]amino.Rule{{ID: "r", Expr: "boom(n)"}}, nil)
	if err != nil {
		t.Fatal(err)
	}
	if _, err := booms.Outcomes([]map[string]any{{"n": "bad", "c": "x"}, {"n": 2, "c": "y"}}); code(err) != amino.CodeRecordValidation {
		t.Fatalf("outcomes: %v", err)
	}
}

func TestSchemaAndExportAreReadWhenTheEngineIsBuilt(t *testing.T) {
	e := mustEngine(t, "struct P { a: Int }\nx: Int {min: 1}\np: P")
	core.SetFault(func(string) error { return errors.New("injected") })
	defer core.SetFault(nil)
	if s := e.Schema(); len(s.Fields) != 2 || s.Lookup("p.a") == nil {
		t.Fatalf("schema: %+v", s)
	}
	if got := e.ExportSchema(); got != "struct P { a: Int }\nx: Int {min: 1}\np: P" {
		t.Fatalf("export: %q", got)
	}
	if _, err := e.Parse("x > 1"); !errors.Is(err, amino.ErrCoreFailed) {
		t.Fatalf("the fault did not reach the core: %v", err)
	}
	if _, err := amino.LoadSchema("x: Int"); !errors.Is(err, amino.ErrCoreFailed) {
		t.Fatalf("LoadSchema hid a failure: %v", err)
	}
	core.SetFault(nil)
	if r, err := e.Eval([]amino.Rule{{ID: "r", Expr: "x > 1"}}, map[string]any{"x": 2, "p": map[string]any{"a": 1}}, nil); err != nil || len(r.Matched) != 1 {
		t.Fatalf("after the fault: %+v %v", r, err)
	}
}

func TestACallbackThatEndsItsGoroutineDiscardsTheInstance(t *testing.T) {
	e := mustEngine(t, "n: Int\nf: (n: Int) -> Bool", amino.WithFunction("f", func(args ...any) (any, error) {
		runtime.Goexit()
		return true, nil
	}))
	_, _, _, before := core.Stats()
	done := make(chan struct{})
	go func() {
		defer close(done)
		_, _ = e.Eval([]amino.Rule{{ID: "r", Expr: "f(n)"}}, map[string]any{"n": 1}, nil)
		t.Error("Eval returned after runtime.Goexit")
	}()
	<-done
	if _, _, _, after := core.Stats(); after != before-1 {
		t.Fatalf("instances: %d before, %d after", before, after)
	}
	if r, err := e.Eval([]amino.Rule{{ID: "r", Expr: "n > 0"}}, map[string]any{"n": 1}, nil); err != nil || len(r.Matched) != 1 {
		t.Fatalf("after: %+v %v", r, err)
	}
}
