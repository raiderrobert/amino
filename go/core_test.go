package amino_test

import (
	"encoding/json"
	"errors"
	"fmt"
	"math"
	"reflect"
	"runtime"
	"strings"
	"sync"
	"testing"
	"time"

	amino "github.com/raiderrobert/amino/go"
	"github.com/raiderrobert/amino/go/internal/core"
)

func outcomeOf(t *testing.T, e *amino.Engine, expr string, record map[string]any) amino.Outcome {
	t.Helper()
	c, err := e.Compile([]amino.Rule{{ID: "q", Expr: expr}}, &amino.MatchConfig{Mode: "score"})
	if err != nil {
		t.Fatalf("%s: %v", expr, err)
	}
	out, err := c.Outcomes([]map[string]any{record})
	if err != nil {
		t.Fatalf("%s: %v", expr, err)
	}
	return out[0]["q"]
}

func TestValidateReportsTypeAndByteOffset(t *testing.T) {
	e := mustEngine(t, "score: Int\nname: Str")
	if ty, err := e.Validate("score"); err != nil || ty != "Int" {
		t.Fatalf("validate: %q %v", ty, err)
	}
	if ty, err := e.Validate("score > 1"); err != nil || ty != "Bool" {
		t.Fatalf("validate: %q %v", ty, err)
	}
	_, err := e.Validate("name = 'é' and nope > 1")
	var ae *amino.Error
	if !errors.As(err, &ae) || ae.Code != amino.CodeUnknownField || ae.Offset != len("name = 'é' and ") {
		t.Fatalf("offset: %+v", err)
	}
	if _, err := amino.LoadSchema("a: Int\nb: Nope"); code(err) != amino.CodeSchemaValidation {
		t.Fatalf("schema error: %+v", err)
	}
	if _, err := e.Compile([]amino.Rule{{ID: "r", Expr: "score"}}, nil); !errors.As(err, &ae) || ae.Code != amino.CodeTypeMismatch || ae.Offset != -1 {
		t.Fatalf("an error not about text: %+v", err)
	}
	if _, err := amino.LoadSchema("a: Int\nb Int"); !errors.As(err, &ae) || ae.Code != amino.CodeSchemaParse || ae.Offset != len("a: Int\nb ") {
		t.Fatalf("schema parse offset: %+v", err)
	}
	if _, err := e.Validate("name = '\xff'"); code(err) != amino.CodeSyntax {
		t.Fatalf("invalid UTF-8: %v", err)
	}
}

func TestParseBuildsTheCheckedTree(t *testing.T) {
	near := amino.OperatorDef{Keyword: "near", BindingPower: 40, InputTypes: []string{"Int", "Int"}, Fn: func(args ...any) (any, error) { return true, nil }}
	e := mustEngine(t, "score: Int?\ntags: List[Str]\nf: (s: Str) -> Int", amino.WithOperator(near))
	x, err := e.Parse("score is not missing and score near f('a') and 'x' in ['x', 'y']")
	if err != nil {
		t.Fatal(err)
	}
	top := x.Root.(*amino.Binary)
	if top.Op != "and" || top.Def.Custom || top.Def.BindingPower != 20 || x.Type != "Bool" {
		t.Fatalf("top: %+v", top)
	}
	left := top.Left.(*amino.Binary)
	presence := left.Left.(*amino.Presence)
	if !presence.Negated || presence.Operand.(*amino.Variable).Name != "score" || presence.TypeName() != "Bool" {
		t.Fatalf("presence: %+v", presence)
	}
	custom := left.Right.(*amino.Binary)
	if !custom.Def.Custom || custom.Def.Fn == nil || custom.Def.Associativity != "none" || custom.Op != "near" {
		t.Fatalf("custom: %+v", custom.Def)
	}
	call := custom.Right.(*amino.Call)
	if call.Name != "f" || call.Type != "Int" || call.Args[0].(*amino.Literal).Value != "a" {
		t.Fatalf("call: %+v", call)
	}
	list := top.Right.(*amino.Binary).Right.(*amino.Literal)
	if list.Type != "List[Str|Str]" || !reflect.DeepEqual(list.Value, []any{"x", "y"}) {
		t.Fatalf("list: %+v", list)
	}
	big, err := e.Parse("score = 9223372036854775807 or score = -1.5")
	if err != nil {
		t.Fatal(err)
	}
	if v := big.Root.(*amino.Binary).Left.(*amino.Binary).Right.(*amino.Literal).Value; v != int64(math.MaxInt64) {
		t.Fatalf("int literal: %#v", v)
	}
	if v := big.Root.(*amino.Binary).Right.(*amino.Binary).Right.(*amino.Literal).Value; v != -1.5 {
		t.Fatalf("float literal: %#v", v)
	}
}

func TestOutcomesReportValuesUnknownAndErrors(t *testing.T) {
	e := mustEngine(t, "score: Int?\nboom: (n: Int) -> Int",
		amino.WithFunction("boom", func(args ...any) (any, error) { return nil, errors.New("no") }))
	if o := outcomeOf(t, e, "score", map[string]any{"score": 2}); o.Kind != amino.OutcomeValue || o.Value != int64(2) {
		t.Fatalf("value: %+v", o)
	}
	if o := outcomeOf(t, e, "score > 1", map[string]any{}); o.Kind != amino.OutcomeUnknown {
		t.Fatalf("unknown: %+v", o)
	}
	if o := outcomeOf(t, e, "boom(score) > 1", map[string]any{"score": 2}); o.Kind != amino.OutcomeError || !strings.HasSuffix(o.Message, ": no") {
		t.Fatalf("error: %+v", o)
	}
}

func TestCallbacksGetAndReturnTypedValues(t *testing.T) {
	var got [][]any
	record := func(args ...any) { got = append(got, args) }
	e := mustEngine(t, "struct P { a: Int, b: Str? }\np: P\nxs: List[Float]\nn: Int\nfp: (p: P, xs: List[Float], o: Int?) -> Float\nraw: (n: Int) -> Float\nbad: (n: Int) -> Int\nnone: (n: Int) -> Int?\nweird: (n: Int) -> Int",
		amino.WithFunction("fp", func(args ...any) (any, error) { record(args...); return 1, nil }),
		amino.WithFunction("raw", func(args ...any) (any, error) { return args[0], nil }),
		amino.WithFunction("bad", func(args ...any) (any, error) { return "x", nil }),
		amino.WithFunction("none", func(args ...any) (any, error) { return nil, nil }),
		amino.WithFunction("weird", func(args ...any) (any, error) { return struct{}{}, nil }),
		amino.WithFunction("undeclared", func(args ...any) (any, error) { return nil, nil }),
		amino.WithType("even", "Int", func(v any) bool { record(v); return v.(int64)%2 == 0 }),
	)
	rec := map[string]any{"p": map[string]any{"a": int8(4)}, "xs": []float64{1, 2.5}, "n": uint16(7)}
	if o := outcomeOf(t, e, "fp(p, xs, n) = 1.0", rec); o.Value != true {
		t.Fatalf("fp: %+v", o)
	}
	if want := []any{map[string]any{"a": int64(4), "b": nil}, []any{1.0, 2.5}, int64(7)}; !reflect.DeepEqual(got[0], want) {
		t.Fatalf("fp args: %#v", got[0])
	}
	if o := outcomeOf(t, e, "raw(n)", rec); o.Value != 7.0 {
		t.Fatalf("an Int returned for a Float: %#v", o)
	}
	if o := outcomeOf(t, e, "bad(n)", rec); o.Kind != amino.OutcomeError || !strings.Contains(o.Message, "not a Int") {
		t.Fatalf("wrong type: %+v", o)
	}
	if o := outcomeOf(t, e, "none(n) is missing", rec); o.Value != true {
		t.Fatalf("nil: %+v", o)
	}
	if o := outcomeOf(t, e, "weird(n)", rec); o.Kind != amino.OutcomeError || !strings.Contains(o.Message, "no JSON form") {
		t.Fatalf("a struct returned: %+v", o)
	}
	typed := mustEngine(t, "x: even", amino.WithType("even", "Int", func(v any) bool { return v.(int64)%2 == 0 }))
	r, err := typed.Eval([]amino.Rule{{ID: "r", Expr: "x is missing"}}, map[string]any{"x": 3}, nil)
	if err != nil || !reflect.DeepEqual(r.Matched, []string{"r"}) || len(r.Diagnostics) != 1 || r.Diagnostics[0].Field != "x" {
		t.Fatalf("validator: %+v %v", r, err)
	}
}

func TestRecordValuesFollowTheJSONDataModel(t *testing.T) {
	e := mustEngine(t, "struct S { v: Int }\nn: Int?\nf: Float?\ns: Str?\nl: List[Str]?\nst: S?")
	missing := func(rec map[string]any, field string) bool {
		t.Helper()
		r, err := e.Eval([]amino.Rule{{ID: "r", Expr: field + " is missing"}}, rec, nil)
		if err != nil {
			t.Fatal(err)
		}
		return len(r.Matched) == 1
	}
	cyclic := map[string]any{}
	cyclic["v"] = cyclic
	deep := any(int64(1))
	for i := 0; i < 200; i++ {
		deep = []any{deep}
	}
	present := map[string]map[string]any{
		"an int8":                {"n": int8(-3)},
		"a uint64 in range":      {"n": uint64(math.MaxInt64)},
		"a json.Number":          {"n": json.Number("9007199254740993")},
		"a float with no part":   {"n": 5.0},
		"a float32":              {"f": float32(1.5)},
		"a large integer":        {"f": uint64(1) << 63},
		"a pointer":              {"s": func() *string { s := "x"; return &s }()},
		"a []string":             {"l": []string{"a"}},
		"a map[string]int":       {"st": map[string]int{"v": 1}},
		"an array":               {"l": [2]string{"a", "b"}},
		"a negative zero":        {"f": math.Copysign(0, -1)},
		"an exact decimal float": {"f": json.Number("1e3")},
	}
	for what, rec := range present {
		for field := range rec {
			if missing(rec, field) {
				t.Errorf("%s: treated as missing", what)
			}
		}
	}
	absent := map[string]map[string]any{
		"a uint64 past Int":      {"n": uint64(1) << 63},
		"a fraction for Int":     {"n": 5.5},
		"NaN":                    {"f": math.NaN()},
		"an infinity":            {"f": math.Inf(1)},
		"a struct":               {"s": struct{}{}},
		"a function":             {"s": func() {}},
		"invalid UTF-8":          {"s": "a\xffb"},
		"a cycle":                {"st": cyclic},
		"nesting past 128":       {"l": deep},
		"a bad json.Number":      {"n": json.Number("1.")},
		"a map with int keys":    {"st": map[int]int{1: 1}},
		"a bool for an Int":      {"n": true},
		"a nil pointer":          {"s": (*string)(nil)},
		"a list with a bad item": {"l": []any{"a", 1}},
	}
	for what, rec := range absent {
		for field := range rec {
			if !missing(rec, field) {
				t.Errorf("%s: not treated as missing", what)
			}
		}
	}
	exact := mustEngine(t, "n: Int")
	r, err := exact.Eval([]amino.Rule{{ID: "r", Expr: "n = 1152921504606846977"}}, map[string]any{"n": int64(1)<<60 + 1}, nil)
	if err != nil || len(r.Matched) != 1 {
		t.Fatalf("exact integer: %+v %v", r, err)
	}
	r, err = exact.Eval([]amino.Rule{{ID: "r", Expr: "n is missing"}}, nil, nil)
	if err != nil || len(r.Matched) != 1 || r.ID != nil {
		t.Fatalf("nil record: %+v %v", r, err)
	}
}

func TestStrictValidationNamesTheField(t *testing.T) {
	e := mustEngine(t, "struct S { v: Int }\ns: S\nn: Int", amino.WithDecisionsMode("strict"))
	_, err := e.Eval([]amino.Rule{{ID: "r", Expr: "n > 1"}}, map[string]any{"s": map[string]any{"v": "x"}, "n": 2}, nil)
	var ae *amino.Error
	if !errors.As(err, &ae) || ae.Code != amino.CodeRecordValidation || ae.Field != "s.v" || amino.CodeDecisionValidation != amino.CodeRecordValidation {
		t.Fatalf("strict: %+v", err)
	}
}

func TestEnginesAreSafeForConcurrentUse(t *testing.T) {
	calls := 0
	var mu sync.Mutex
	e := mustEngine(t, "n: Int\nf: (n: Int) -> Int", amino.WithFunction("f", func(args ...any) (any, error) {
		mu.Lock()
		calls++
		mu.Unlock()
		return args[0].(int64) * 2, nil
	}))
	rules, err := e.Compile([]amino.Rule{{ID: "big", Expr: "f(n) > n and n > 10"}}, nil)
	if err != nil {
		t.Fatal(err)
	}
	var wg sync.WaitGroup
	errs := make(chan error, 32)
	for g := 0; g < 32; g++ {
		wg.Add(1)
		go func(g int) {
			defer wg.Done()
			for i := 0; i < 50; i++ {
				n := g*100 + i
				r, err := rules.EvalOne(map[string]any{"n": n})
				if err != nil {
					errs <- err
					return
				}
				if (len(r.Matched) == 1) != (n > 10) {
					errs <- fmt.Errorf("n=%d: %+v", n, r)
					return
				}
				if _, err := e.Parse(fmt.Sprintf("n > %d", n)); err != nil {
					errs <- err
					return
				}
			}
		}(g)
	}
	wg.Wait()
	close(errs)
	for err := range errs {
		t.Fatal(err)
	}
	if calls != 32*50 {
		t.Fatalf("calls: %d", calls)
	}
}

func TestACallbackMayCallAmino(t *testing.T) {
	var e *amino.Engine
	e = mustEngine(t, "n: Int\nf: (n: Int) -> Bool", amino.WithFunction("f", func(args ...any) (any, error) {
		n := args[0].(int64)
		if n <= 0 {
			return true, nil
		}
		r, err := e.Eval([]amino.Rule{{ID: "r", Expr: "f(n)"}}, map[string]any{"n": n - 1}, nil)
		return err == nil && len(r.Matched) == 1, err
	}))
	r, err := e.Eval([]amino.Rule{{ID: "r", Expr: "f(n)"}}, map[string]any{"n": 5}, nil)
	if err != nil || len(r.Matched) != 1 {
		t.Fatalf("nested: %+v %v", r, err)
	}
}

func TestACallbackPanicReachesTheCaller(t *testing.T) {
	calls := 0
	e := mustEngine(t, "n: Int\nf: (n: Int) -> Bool", amino.WithFunction("f", func(args ...any) (any, error) {
		calls++
		if args[0].(int64) == 1 {
			panic("boom")
		}
		return true, nil
	}))
	rules, err := e.Compile([]amino.Rule{{ID: "r", Expr: "f(n)"}}, nil)
	if err != nil {
		t.Fatal(err)
	}
	func() {
		defer func() {
			if p := recover(); p != "boom" {
				t.Fatalf("recovered %v", p)
			}
		}()
		_, _ = rules.Eval([]map[string]any{{"n": 0}, {"n": 1}, {"n": 2}})
		t.Fatal("no panic")
	}()
	if calls != 2 {
		t.Fatalf("callbacks ran after the panic: %d calls", calls)
	}
	r, err := rules.EvalOne(map[string]any{"n": 2})
	if err != nil || len(r.Matched) != 1 {
		t.Fatalf("after a panic: %+v %v", r, err)
	}
}

func TestGarbageCollectedEnginesAreFreed(t *testing.T) {
	keep := mustEngine(t, "n: Int")
	if _, err := keep.Eval([]amino.Rule{{ID: "r", Expr: "n > 1"}}, map[string]any{"n": 2}, nil); err != nil {
		t.Fatal(err)
	}
	for i := 0; i < 50; i++ {
		e := mustEngine(t, fmt.Sprintf("n%d: Int", i))
		if _, err := e.Eval([]amino.Rule{{ID: "r", Expr: fmt.Sprintf("n%d > 1", i)}}, map[string]any{}, nil); err != nil {
			t.Fatal(err)
		}
	}
	deadline := time.Now().Add(10 * time.Second)
	for {
		runtime.GC()
		engines, rules, _, _ := core.Stats()
		if engines <= 10 && rules <= 10 {
			break
		}
		if time.Now().After(deadline) {
			t.Fatalf("still held: %d engines, %d rule sets", engines, rules)
		}
		time.Sleep(20 * time.Millisecond)
	}
	runtime.KeepAlive(keep)
}

func TestOptionsTheCoreRefuses(t *testing.T) {
	refused := map[string][]amino.Option{
		"a built-in type replaced":    {amino.WithType("email", "Str", func(any) bool { return true })},
		"a type registered twice":     {amino.WithType("sku", "Str", nil), amino.WithType("sku", "Str", nil)},
		"a bad base type":             {amino.WithType("sku", "Text", nil)},
		"an unknown operator in list": {amino.WithOperatorList("=", "bogus")},
		"an unknown preset":           {amino.WithOperators("everything")},
		"a wildcard input type":       {amino.WithOperator(amino.OperatorDef{Keyword: "near", BindingPower: 40, InputTypes: []string{"*", "Int"}})},
		"no input types":              {amino.WithOperator(amino.OperatorDef{Keyword: "near", BindingPower: 40})},
		"a bad associativity":         {amino.WithOperator(amino.OperatorDef{Keyword: "near", BindingPower: 40, Associativity: "sideways", InputTypes: []string{"Int", "Int"}})},
		"a bad kind":                  {amino.WithOperator(amino.OperatorDef{Keyword: "near", Kind: "postfix", BindingPower: 40, InputTypes: []string{"Int", "Int"}})},
		"a symbol and a keyword":      {amino.WithOperator(amino.OperatorDef{Symbol: "~", Keyword: "near", BindingPower: 40, InputTypes: []string{"Int", "Int"}})},
		"a zero binding power":        {amino.WithOperator(amino.OperatorDef{Keyword: "near", InputTypes: []string{"Int", "Int"}})},
	}
	for what, opts := range refused {
		if _, err := amino.LoadSchema("a: Int", opts...); code(err) != amino.CodeConfig && code(err) != amino.CodeOperatorConflict {
			t.Errorf("%s: %v", what, err)
		}
	}
	minimal := mustEngine(t, "a: Int\nb: Bool", amino.WithOperatorList())
	if _, err := minimal.Parse("b and not b"); err != nil {
		t.Fatal(err)
	}
	if _, err := minimal.Parse("a = 1"); err == nil {
		t.Fatal("= enabled by an empty list")
	}
}
