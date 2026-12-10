package backend_test

import (
	"encoding/json"
	"errors"
	"os"
	"path/filepath"
	"regexp"
	"strings"
	"testing"

	amino "github.com/raiderrobert/amino/go"
	"github.com/raiderrobert/amino/go/backend"
)

// TestCorpusUnsupported runs the compile half of SPEC.md section 10.5 for
// this host's two SQL targets: every eval case marked "sql": "unsupported",
// and every case with a reject field, must fail to compile with the code
// unsupported. A corpus run maps each leaf field path to a column named with
// its segments joined by underscores, and configures no function for SQL.
// Cases whose xfail map has a "go/postgres" or "go/clickhouse" entry are
// expected failures for that target. Comparing selected rows needs a live
// database and a driver, which this module does not depend on.
func TestCorpusUnsupported(t *testing.T) {
	files, _ := filepath.Glob(filepath.Join("..", "..", "spec", "conformance", "eval", "*.json"))
	if len(files) == 0 {
		t.Fatal("no eval corpus files found")
	}
	for _, path := range files {
		raw, err := os.ReadFile(path)
		if err != nil {
			t.Fatal(err)
		}
		var f struct {
			Schema string `json:"schema"`
			Types  []struct {
				Name string `json:"name"`
				Base string `json:"base"`
			} `json:"types"`
			Cases []struct {
				Expression string            `json:"expression"`
				Reject     string            `json:"reject"`
				SQL        string            `json:"sql"`
				XFail      map[string]string `json:"xfail"`
			} `json:"cases"`
		}
		if err := json.Unmarshal(raw, &f); err != nil {
			t.Fatalf("%s: %v", path, err)
		}
		columns := leafColumns(f.Schema)
		targets := map[string]func(*amino.Expression) (backend.Query, error){
			"postgres":   backend.Postgres{Columns: columns}.Compile,
			"clickhouse": backend.ClickHouse{Columns: columns}.Compile,
		}
		for _, c := range f.Cases {
			if c.SQL != "unsupported" && c.Reject == "" {
				continue
			}
			for name, compile := range targets {
				c, name, compile := c, name, compile
				t.Run(name+"/"+filepath.Base(path)+"/"+c.Expression, func(t *testing.T) {
					failure := ""
					var opts []amino.Option
					for _, d := range f.Types {
						opts = append(opts, amino.WithType(d.Name, d.Base, nil))
					}
					engine, err := amino.LoadSchema(f.Schema, opts...)
					if err != nil {
						failure = "schema: " + err.Error()
					} else if expr, err := engine.Parse(c.Expression); err != nil {
						failure = "parse: " + err.Error()
					} else if _, err := compile(expr); err == nil {
						failure = "expected unsupported, got SQL"
					} else {
						var ae *amino.Error
						if !errors.As(err, &ae) || ae.Code != amino.CodeUnsupported {
							failure = "expected unsupported, got " + err.Error()
						}
					}
					if reason, ok := c.XFail["go/"+name]; ok {
						if failure == "" {
							t.Fatalf("marked xfail for go/%s but passed; remove the marker: %s", name, reason)
						}
						t.Skipf("expected failure: go/%s: %s", name, reason)
					}
					if failure != "" {
						t.Fatal(failure)
					}
				})
			}
		}
	}
}

var fieldLine = regexp.MustCompile(`^\s*(\w+)\s*:\s*(\w+)`)

// leafColumns maps each dotted field path of a struct field to the column a
// corpus run uses for it, the path's segments joined by underscores.
func leafColumns(schema string) map[string]string {
	structs := map[string][][2]string{}
	var top [][2]string
	for _, line := range strings.Split(schema, "\n") {
		if strings.HasPrefix(strings.TrimSpace(line), "struct ") {
			name := strings.Fields(line)[1]
			body := line[strings.Index(line, "{")+1 : strings.LastIndex(line, "}")]
			for _, part := range strings.Split(body, ",") {
				if m := fieldLine.FindStringSubmatch(part); m != nil {
					structs[name] = append(structs[name], [2]string{m[1], m[2]})
				}
			}
		} else if m := fieldLine.FindStringSubmatch(line); m != nil && !strings.Contains(line, "(") {
			top = append(top, [2]string{m[1], m[2]})
		}
	}
	out := map[string]string{}
	var walk func(prefix string, fields [][2]string)
	walk = func(prefix string, fields [][2]string) {
		for _, f := range fields {
			path := prefix + f[0]
			if sub, ok := structs[f[1]]; ok {
				walk(path+".", sub)
			} else if strings.Contains(path, ".") {
				out[path] = strings.ReplaceAll(path, ".", "_")
			}
		}
	}
	walk("", top)
	return out
}
