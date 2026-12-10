// Command bench measures the Go package on the corpus inputs, the same workloads bench_ts.mjs measures for the npm
// package: validate-as-you-type (every prefix of every corpus expression), whole expressions, the length and depth
// limit cases, engine construction, and evaluation of the eval corpus. It also measures the throughput of
// evaluation from many goroutines at once, and, with -cold, the first engine of a fresh process, which includes compiling the
// WebAssembly module.
//
// It builds against the package in ../../../go. To measure another version, such as the pure Go package from before
// it moved onto the core, run bench.sh with that version's directory.
//
// Usage: go run . [-cold] [-label name]
package main

import (
	"encoding/json"
	"flag"
	"fmt"
	"os"
	"path/filepath"
	"runtime"
	"sort"
	"strings"
	"sync"
	"time"

	amino "github.com/raiderrobert/amino/go"
)

const corpus = "../../../spec/conformance"

type doc struct {
	Schema  string           `json:"schema"`
	Records []map[string]any `json:"records"`
	Cases   []struct {
		Expression string `json:"expression"`
		Reject     string `json:"reject"`
	} `json:"cases"`
}

func read(path string) doc {
	raw, err := os.ReadFile(filepath.Join(corpus, path))
	if err != nil {
		panic(err)
	}
	var d doc
	dec := json.NewDecoder(strings.NewReader(string(raw)))
	dec.UseNumber()
	if err := dec.Decode(&d); err != nil {
		panic(err)
	}
	for _, r := range d.Records {
		for k, v := range r {
			if n, ok := v.(json.Number); ok {
				if i, err := n.Int64(); err == nil {
					r[k] = i
				} else if f, err := n.Float64(); err == nil {
					r[k] = f
				}
			}
		}
	}
	return d
}

func timeLoop(fn func(), min time.Duration) time.Duration {
	iters := 0
	start := time.Now()
	for time.Since(start) < min {
		fn()
		iters++
	}
	return time.Since(start) / time.Duration(iters)
}

func us(d time.Duration) float64 { return float64(d.Nanoseconds()) / 1e3 }
func ms(d time.Duration) float64 { return float64(d.Nanoseconds()) / 1e6 }

type validator interface {
	Validate(string) (string, error)
}

func main() {
	cold := flag.Bool("cold", false, "measure only the first engine of this process")
	label := flag.String("label", "amino", "the name to report the results under")
	flag.Parse()
	parseDoc := read("parse/standard.json")
	if *cold {
		start := time.Now()
		e, err := amino.LoadSchema(parseDoc.Schema)
		if err != nil {
			panic(err)
		}
		if _, err := e.Parse("score > 1"); err != nil {
			panic(err)
		}
		out, _ := json.Marshal(map[string]any{*label: map[string]any{"firstEngineAndParseMs": ms(time.Since(start))}})
		fmt.Println(string(out))
		return
	}
	evalDocs := []doc{read("eval/basic.json"), read("eval/missing.json"), read("eval/strings.json"), read("eval/validation.json")}
	type typedSet struct {
		schema string
		exprs  []string
	}
	typed := []typedSet{{schema: parseDoc.Schema}, {schema: evalDocs[0].Schema}}
	for _, c := range parseDoc.Cases {
		if !strings.HasPrefix(c.Expression, "@") {
			typed[0].exprs = append(typed[0].exprs, c.Expression)
		}
	}
	for _, c := range evalDocs[0].Cases {
		typed[1].exprs = append(typed[1].exprs, c.Expression)
	}
	results := map[string]float64{}
	engines := make([]*amino.Engine, len(typed))
	type prefix struct {
		engine int
		text   string
	}
	var prefixes, whole []prefix
	for i, t := range typed {
		e, err := amino.LoadSchema(t.schema)
		if err != nil {
			panic(err)
		}
		engines[i] = e
		for _, x := range t.exprs {
			runes := []rune(x)
			for k := range runes {
				prefixes = append(prefixes, prefix{i, string(runes[:k+1])})
			}
			whole = append(whole, prefix{i, x})
		}
	}
	measureKeystrokes := func(name string, check func(e *amino.Engine, text string)) {
		sweep := func() {
			for _, p := range prefixes {
				check(engines[p.engine], p.text)
			}
		}
		for w := 0; w < 20; w++ {
			sweep()
		}
		results[name+"MeanUs"] = us(timeLoop(sweep, time.Second)) / float64(len(prefixes))
		var single []float64
		for r := 0; r < 5; r++ {
			for _, p := range prefixes {
				s := time.Now()
				check(engines[p.engine], p.text)
				single = append(single, us(time.Since(s)))
			}
		}
		sort.Float64s(single)
		results[name+"P50Us"] = single[len(single)/2]
		results[name+"P99Us"] = single[len(single)*99/100]
	}
	parse := func(e *amino.Engine, text string) { _, _ = e.Parse(text) }
	results["keystrokes"] = float64(len(prefixes))
	measureKeystrokes("keystrokeParse", parse)
	if _, ok := any(engines[0]).(validator); ok {
		measureKeystrokes("keystrokeValidate", func(e *amino.Engine, text string) { _, _ = any(e).(validator).Validate(text) })
	}
	results["wholeExpressionParseMeanUs"] = us(timeLoop(func() {
		for _, p := range whole {
			parse(engines[p.engine], p.text)
		}
	}, 300*time.Millisecond)) / float64(len(whole))
	long := "score > 1" + strings.Repeat(" ", 10000-9)
	deep := strings.Repeat("(", 100) + "score > 1" + strings.Repeat(")", 100)
	results["long10000Us"] = us(timeLoop(func() { parse(engines[0], long) }, 300*time.Millisecond))
	results["deep100Us"] = us(timeLoop(func() { parse(engines[0], deep) }, 300*time.Millisecond))
	results["engineConstructUs"] = us(timeLoop(func() { _, _ = amino.LoadSchema(parseDoc.Schema) }, 300*time.Millisecond))

	type ruleSet struct {
		rules   *amino.CompiledRules
		records []map[string]any
	}
	var sets []ruleSet
	pairs := 0
	for _, d := range evalDocs {
		e, err := amino.LoadSchema(d.Schema)
		if err != nil {
			panic(err)
		}
		for _, c := range d.Cases {
			if c.Reject != "" {
				continue
			}
			r, err := e.Compile([]amino.Rule{{ID: "q", Expr: c.Expression}}, nil)
			if err != nil {
				continue
			}
			sets = append(sets, ruleSet{r, d.Records})
			pairs += len(d.Records)
		}
	}
	results["evalCorpusUsPerRecordExpression"] = us(timeLoop(func() {
		for _, s := range sets {
			_, _ = s.rules.Eval(s.records)
		}
	}, 300*time.Millisecond)) / float64(pairs)
	var big []map[string]any
	for i := 0; i < 100; i++ {
		big = append(big, evalDocs[0].Records...)
	}
	bigEngine, _ := amino.LoadSchema(evalDocs[0].Schema)
	bigRule, err := bigEngine.Compile([]amino.Rule{{ID: "r", Expr: "score > 40 and active = true or name contains 'ob'"}}, nil)
	if err != nil {
		panic(err)
	}
	results["eval1200RecordsMs"] = ms(timeLoop(func() { _, _ = bigRule.Eval(big) }, 300*time.Millisecond))
	results["evalOneRecordUs"] = us(timeLoop(func() { _, _ = bigRule.EvalOne(big[0]) }, 300*time.Millisecond))
	workers := runtime.GOMAXPROCS(0)
	results["goroutines"] = float64(workers)
	// The wall time of one batch on each goroutine at once, divided by the number of batches: the time per batch at
	// that throughput, not the latency any one caller sees.
	results["parallelThroughputMsPer1200RecordBatch"] = ms(timeLoop(func() {
		var wg sync.WaitGroup
		for w := 0; w < workers; w++ {
			wg.Add(1)
			go func() {
				defer wg.Done()
				_, _ = bigRule.Eval(big)
			}()
		}
		wg.Wait()
	}, time.Second)) / float64(workers)
	out, _ := json.MarshalIndent(map[string]any{*label: results, "go": runtime.Version()}, "", "  ")
	fmt.Println(string(out))
}
