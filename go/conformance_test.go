package amino_test

import (
	"bytes"
	"encoding/hex"
	"encoding/json"
	"errors"
	"math"
	"os"
	"path/filepath"
	"sort"
	"strings"
	"testing"

	amino "github.com/raiderrobert/amino/go"
)

// The corpus in ../spec/conformance is the executable half of spec/SPEC.md.
// Cases whose xfail map has a "go" entry are expected failures for this host;
// entries for other hosts are ignored and the case is required to pass here.

const corpusDir = "../spec/conformance"

// typeDef is a custom type a parse or eval file registers, with a corpus test validator.
type typeDef struct {
	Name      string `json:"name"`
	Base      string `json:"base"`
	Validator string `json:"validator"`
}

// testValidators are the corpus test validators defined in spec/conformance/README.md.
var testValidators = map[string]func(any) bool{
	"accept":    func(any) bool { return true },
	"true_only": func(v any) bool { return v == true },
}

func typeOptions(types []typeDef) []amino.Option {
	var opts []amino.Option
	for _, d := range types {
		opts = append(opts, amino.WithType(d.Name, d.Base, testValidators[d.Validator]))
	}
	return opts
}

type parseFile struct {
	Types     []typeDef       `json:"types"`
	Schema    string          `json:"schema"`
	Operators json.RawMessage `json:"operators"`
	Cases     []parseCase     `json:"cases"`
}

type operatorSet struct {
	Preset string        `json:"preset"`
	Custom []operatorDef `json:"custom"`
}

type operatorDef struct {
	Token         string   `json:"token"`
	Fixity        string   `json:"fixity"`
	BindingPower  int      `json:"binding_power"`
	Associativity string   `json:"associativity"`
	InputTypes    []string `json:"input_types"`
	ResultType    string   `json:"result_type"`
}

type parseCase struct {
	Name       string            `json:"name"`
	Expression string            `json:"expression"`
	Text       *encodedText      `json:"expression_text"`
	Expect     string            `json:"expect"`
	Type       string            `json:"type"`
	Error      string            `json:"error"`
	XFail      map[string]string `json:"xfail"`
}

type schemaFile struct {
	Cases []schemaCase `json:"cases"`
}

type schemaCase struct {
	Name   string            `json:"name"`
	Schema string            `json:"schema"`
	Expect string            `json:"expect"`
	Error  string            `json:"error"`
	XFail  map[string]string `json:"xfail"`
}

type evalFile struct {
	Types      []typeDef         `json:"types"`
	Schema     string            `json:"schema"`
	Functions  map[string]string `json:"functions"`
	Records    []map[string]any  `json:"records"`
	RecordText []recordText      `json:"record_text"`
	Cases      []evalCase        `json:"cases"`
}

// encodedText carries text that JSON cannot: this host, whose strings are
// bytes, builds it from the UTF-8 form, which may be invalid UTF-8.
type encodedText struct {
	UTF8 string `json:"utf8"`
}

type recordText struct {
	ID    int64  `json:"id"`
	Field string `json:"field"`
	UTF8  string `json:"utf8"`
}

func fromHex(t *testing.T, s string) string {
	t.Helper()
	b, err := hex.DecodeString(s)
	if err != nil {
		t.Fatalf("bad utf8 hex %q: %v", s, err)
	}
	return string(b)
}

type evalCase struct {
	Expression string            `json:"expression"`
	Matches    []int64           `json:"matches"`
	Unknown    []int64           `json:"unknown"`
	Error      []int64           `json:"error"`
	Reject     string            `json:"reject"`
	XFail      map[string]string `json:"xfail"`
}

// operatorOptions turns a parse file's operators field, a preset name, a
// list of built-in tokens, or a preset with custom definitions, into options.
// Custom operators get a placeholder implementation, since parse cases never
// evaluate them.
func operatorOptions(t *testing.T, raw json.RawMessage) []amino.Option {
	t.Helper()
	if len(raw) == 0 {
		return nil
	}
	var preset string
	if json.Unmarshal(raw, &preset) == nil {
		return []amino.Option{amino.WithOperators(preset)}
	}
	var list []string
	if json.Unmarshal(raw, &list) == nil {
		return []amino.Option{amino.WithOperatorList(list...)}
	}
	var set operatorSet
	if err := json.Unmarshal(raw, &set); err != nil {
		t.Fatalf("operators: %v", err)
	}
	opts := []amino.Option{amino.WithOperators(set.Preset)}
	for _, d := range set.Custom {
		def := amino.OperatorDef{
			Kind:          d.Fixity,
			Fn:            func(args ...any) (any, error) { return nil, nil },
			BindingPower:  d.BindingPower,
			Associativity: d.Associativity,
			InputTypes:    d.InputTypes,
			ReturnType:    d.ResultType,
		}
		if r := d.Token[0]; (r >= 'a' && r <= 'z') || (r >= 'A' && r <= 'Z') || r == '_' {
			def.Keyword = d.Token
		} else {
			def.Symbol = d.Token
		}
		opts = append(opts, amino.WithOperator(def))
	}
	return opts
}

// testFunctions are the corpus test functions defined in spec/conformance/README.md.
var testFunctions = map[string]amino.Func{
	"fail":    func(args ...any) (any, error) { return nil, errors.New("corpus test function fail") },
	"is_null": func(args ...any) (any, error) { return len(args) == 0 || args[0] == nil, nil },
	"is_negative_zero": func(args ...any) (any, error) {
		f, ok := args[0].(float64)
		return ok && f == 0 && math.Signbit(f), nil
	},
	"negative_zero": func(args ...any) (any, error) { return math.Copysign(0, -1), nil },
}

// sources are the schema texts the parse and eval cases run against: each file's schema, and its export, which must
// denote the same schema (SPEC.md §5.10, spec/conformance/README.md).
var sources = []string{"schema", "export"}

// schemaFrom returns a file's schema text, or for "export" the export of that schema with the file's custom types.
func schemaFrom(t *testing.T, source, schema string, types []typeDef) string {
	t.Helper()
	if source == "schema" {
		return schema
	}
	e, err := amino.LoadSchema(schema, typeOptions(types)...)
	if err != nil {
		return schema
	}
	return e.ExportSchema()
}

func xfailForGo(xfail map[string]string) (string, bool) {
	reason, ok := xfail["go"]
	return "go: " + reason, ok
}

func loadJSON(t *testing.T, path string, into any) {
	t.Helper()
	raw, err := os.ReadFile(path)
	if err != nil {
		t.Fatalf("read %s: %v", path, err)
	}
	dec := json.NewDecoder(bytes.NewReader(raw))
	dec.UseNumber()
	if err := dec.Decode(into); err != nil {
		t.Fatalf("decode %s: %v", path, err)
	}
}

// normalize converts json.Number to int64 or float64, recursively, so records
// look the way application code would build them.
func normalize(v any) any {
	switch x := v.(type) {
	case json.Number:
		if i, err := x.Int64(); err == nil {
			return i
		}
		f, _ := x.Float64()
		return f
	case map[string]any:
		out := make(map[string]any, len(x))
		for k, e := range x {
			out[k] = normalize(e)
		}
		return out
	case []any:
		out := make([]any, len(x))
		for i, e := range x {
			out[i] = normalize(e)
		}
		return out
	}
	return v
}

func expandMacro(expr string) string {
	if !strings.HasPrefix(expr, "@") {
		return expr
	}
	parts := strings.SplitN(expr[1:], ":", 3)
	n := 0
	for _, ch := range parts[1] {
		n = n*10 + int(ch-'0')
	}
	text := ""
	if len(parts) == 3 {
		text = parts[2]
	}
	switch parts[0] {
	case "deep":
		if text == "" {
			text = "score > 1"
		}
		return strings.Repeat("(", n) + text + strings.Repeat(")", n)
	case "open":
		return strings.Repeat("(", n) + text
	case "long":
		head := "score > 1"
		return head + strings.Repeat(" ", n-len(head)-len(text)) + text
	}
	panic("unknown macro " + expr)
}

func TestConformanceParse(t *testing.T) {
	files, _ := filepath.Glob(filepath.Join(corpusDir, "parse", "*.json"))
	if len(files) == 0 {
		t.Fatal("no parse corpus files found")
	}
	for _, path := range files {
		var f parseFile
		loadJSON(t, path, &f)
		for _, source := range sources {
			engine, err := amino.LoadSchema(schemaFrom(t, source, f.Schema, f.Types), append(operatorOptions(t, f.Operators), typeOptions(f.Types)...)...)
			if err != nil {
				t.Fatalf("%s: schema: %v", path, err)
			}
			for _, c := range f.Cases {
				c := c
				t.Run(source+"/"+filepath.Base(path)+"/"+c.Name, func(t *testing.T) {
					text := expandMacro(c.Expression)
					if c.Text != nil {
						text = fromHex(t, c.Text.UTF8)
					}
					expr, err := engine.Parse(text)
					var failure string
					switch c.Expect {
					case "accept":
						if err != nil {
							failure = "expected accept, got " + err.Error()
						} else if expr.Type != c.Type {
							failure = "expected type " + c.Type + ", got " + expr.Type
						}
					case "reject":
						var ae *amino.Error
						if err == nil {
							failure = "expected reject with " + c.Error + ", got accept"
						} else if !errors.As(err, &ae) {
							failure = "expected *amino.Error, got " + err.Error()
						} else if string(ae.Code) != c.Error {
							failure = "expected code " + c.Error + ", got " + string(ae.Code)
						}
					default:
						t.Fatalf("bad expect %q", c.Expect)
					}
					if reason, ok := xfailForGo(c.XFail); ok {
						if failure == "" {
							t.Fatalf("marked xfail for go but passed; remove the marker: %s", reason)
						}
						t.Skipf("expected failure: %s", reason)
					}
					if failure != "" {
						t.Fatal(failure)
					}
				})
			}
		}
	}
}

func TestConformanceEval(t *testing.T) {
	files, _ := filepath.Glob(filepath.Join(corpusDir, "eval", "*.json"))
	if len(files) == 0 {
		t.Fatal("no eval corpus files found")
	}
	for _, path := range files {
		var f evalFile
		loadJSON(t, path, &f)
		opts := typeOptions(f.Types)
		for name, impl := range f.Functions {
			opts = append(opts, amino.WithFunction(name, testFunctions[impl]))
		}
		for _, source := range sources {
			engine, schemaErr := amino.LoadSchema(schemaFrom(t, source, f.Schema, f.Types), opts...)
			records := make([]map[string]any, len(f.Records))
			for i, r := range f.Records {
				records[i] = normalize(r).(map[string]any)
				for _, rt := range f.RecordText {
					if records[i]["id"] == rt.ID {
						records[i][rt.Field] = fromHex(t, rt.UTF8)
					}
				}
			}
			for _, c := range f.Cases {
				c := c
				t.Run(source+"/"+filepath.Base(path)+"/"+c.Expression, func(t *testing.T) {
					var failure string
					if schemaErr != nil {
						failure = "schema: " + schemaErr.Error()
					} else if c.Reject != "" {
						failure = expectReject(engine, c, records)
					} else if compiled, err := engine.Compile([]amino.Rule{{ID: "q", Expr: c.Expression}}, nil); err != nil {
						failure = "compile: " + err.Error()
					} else if results, err := compiled.Eval(records); err != nil {
						failure = "eval: " + err.Error()
					} else if outcomes, err := compiled.Outcomes(records); err != nil {
						failure = "outcomes: " + err.Error()
					} else {
						var matched, unknown, failed []int64
						for i, r := range results {
							if len(r.Matched) == 1 {
								matched = append(matched, r.ID.(int64))
							}
							switch o := outcomes[i]["q"]; o.Kind {
							case amino.OutcomeUnknown:
								unknown = append(unknown, r.ID.(int64))
							case amino.OutcomeError:
								failed = append(failed, r.ID.(int64))
							}
						}
						failure = compareIDs("matches", c.Matches, matched) + compareIDs("unknown", c.Unknown, unknown) + compareIDs("error", c.Error, failed)
					}
					if reason, ok := xfailForGo(c.XFail); ok {
						if failure == "" {
							t.Fatalf("marked xfail for go but passed; remove the marker: %s", reason)
						}
						t.Skipf("expected failure: %s", reason)
					}
					if failure != "" {
						t.Fatal(failure)
					}
				})
			}
		}
	}
}

func TestConformanceSchema(t *testing.T) {
	files, _ := filepath.Glob(filepath.Join(corpusDir, "schema", "*.json"))
	if len(files) == 0 {
		t.Fatal("no schema corpus files found")
	}
	for _, path := range files {
		var f schemaFile
		loadJSON(t, path, &f)
		for _, c := range f.Cases {
			c := c
			t.Run(filepath.Base(path)+"/"+c.Name, func(t *testing.T) {
				_, err := amino.LoadSchema(c.Schema)
				var failure string
				switch c.Expect {
				case "accept":
					if err != nil {
						failure = "expected accept, got " + err.Error()
					}
				case "reject":
					var ae *amino.Error
					if err == nil {
						failure = "expected reject with " + c.Error + ", got accept"
					} else if !errors.As(err, &ae) {
						failure = "expected *amino.Error, got " + err.Error()
					} else if string(ae.Code) != c.Error {
						failure = "expected code " + c.Error + ", got " + string(ae.Code)
					}
				default:
					t.Fatalf("bad expect %q", c.Expect)
				}
				if reason, ok := xfailForGo(c.XFail); ok {
					if failure == "" {
						t.Fatalf("marked xfail for go but passed; remove the marker: %s", reason)
					}
					t.Skipf("expected failure: %s", reason)
				}
				if failure != "" {
					t.Fatal(failure)
				}
			})
		}
	}
}

// expectReject requires compiling and evaluating the case to fail with its code.
func expectReject(engine *amino.Engine, c evalCase, records []map[string]any) string {
	compiled, err := engine.Compile([]amino.Rule{{ID: "q", Expr: c.Expression}}, nil)
	if err == nil {
		_, err = compiled.Eval(records)
	}
	var ae *amino.Error
	if err == nil {
		return "expected reject with " + c.Reject + ", got matches"
	}
	if !errors.As(err, &ae) || string(ae.Code) != c.Reject {
		return "expected code " + c.Reject + ", got " + err.Error()
	}
	return ""
}

// compareIDs describes how got differs from want, or returns "" when they hold the same ids.
func compareIDs(what string, want, got []int64) string {
	sort.Slice(got, func(i, j int) bool { return got[i] < got[j] })
	if want == nil {
		want = []int64{}
	}
	if got == nil {
		got = []int64{}
	}
	same := len(got) == len(want)
	for i := 0; same && i < len(got); i++ {
		same = got[i] == want[i]
	}
	if same {
		return ""
	}
	return what + " differ: want " + join(want) + ", got " + join(got) + "; "
}

func join(ids []int64) string {
	parts := make([]string, len(ids))
	for i, id := range ids {
		parts[i] = jsonString(id)
	}
	return "[" + strings.Join(parts, ", ") + "]"
}

func jsonString(v any) string {
	b, _ := json.Marshal(v)
	return string(b)
}

// TestConformanceExport checks SPEC.md section 5.10 on every schema the corpus accepts: the export loads, with the
// same custom types, into an engine whose export is the same text, and the schema's declarations export to it too.
func TestConformanceExport(t *testing.T) {
	type accepted struct {
		label, schema string
		types         []typeDef
	}
	var all []accepted
	files, _ := filepath.Glob(filepath.Join(corpusDir, "schema", "*.json"))
	for _, path := range files {
		var f schemaFile
		loadJSON(t, path, &f)
		for _, c := range f.Cases {
			if c.Expect == "accept" {
				all = append(all, accepted{filepath.Base(path) + "/" + c.Name, c.Schema, nil})
			}
		}
	}
	for _, kind := range []string{"parse", "eval"} {
		files, _ := filepath.Glob(filepath.Join(corpusDir, kind, "*.json"))
		for _, path := range files {
			var f struct {
				Schema string    `json:"schema"`
				Types  []typeDef `json:"types"`
			}
			loadJSON(t, path, &f)
			all = append(all, accepted{kind + "/" + filepath.Base(path), f.Schema, f.Types})
		}
	}
	for _, a := range all {
		t.Run(a.label, func(t *testing.T) {
			e, err := amino.LoadSchema(a.schema, typeOptions(a.types)...)
			if err != nil {
				t.Fatal(err)
			}
			exported := e.ExportSchema()
			again, err := amino.LoadSchema(exported, typeOptions(a.types)...)
			if err != nil {
				t.Fatalf("the export does not load: %v\n%s", err, exported)
			}
			if again.ExportSchema() != exported {
				t.Fatalf("the export does not round-trip:\n%s\n%s", exported, again.ExportSchema())
			}
			if got, err := again.Schema().Export(); err != nil || got != exported {
				t.Fatalf("the declarations export differently: %v\n%s\n%s", err, got, exported)
			}
		})
	}
}
