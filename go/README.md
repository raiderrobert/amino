# amino for Go

Parse, type-check, and evaluate amino expressions in process, and compile them to Postgres and ClickHouse. The package runs the Rust core in [`../rust/`](../rust/README.md), the reference implementation, compiled to WebAssembly and embedded in the package, on [wazero](https://wazero.io), a WebAssembly runtime written in Go. It needs no cgo, follows [`../spec/SPEC.md`](../spec/SPEC.md) exactly, and passes every case in [`../spec/conformance/`](../spec/conformance/README.md), including each eval case's `unknown` and `error` lists. Upgrading from the pure Go version? [CHANGELOG.md](CHANGELOG.md) lists every change you can notice and what to do about each.

Go 1.25 or newer. Module path `github.com/raiderrobert/amino/go`. Its only direct dependency is wazero.

```bash
go get github.com/raiderrobert/amino/go@latest
```

Releases are tagged `go/vX.Y.Z`, as Go requires for a module in a subdirectory, at the same commit as the `vX.Y.Z` tag of the Python and npm packages.

The WebAssembly module, `internal/core/amino.wasm`, is committed, so `go get` needs nothing else. CI rebuilds it from the Rust sources and fails if the result differs by a byte.

## Use

```go
import (
    amino "github.com/raiderrobert/amino/go"
    "github.com/raiderrobert/amino/go/backend"
)

engine, err := amino.LoadSchema(`
credit_score: Int
state_code: Str
income: Int
`)

// As a rules engine: hold the rules fixed, stream records past them.
result, err := engine.Eval(
    []amino.Rule{{ID: "decline", Expr: "credit_score < 600 and state_code in ['CA', 'NY']"}},
    map[string]any{"credit_score": 580, "state_code": "CA", "income": 45000},
    nil,
)
result.Matched // ["decline"]

// As a query language: parse once, compile for the store.
expr, err := engine.Parse("credit_score < 600 and state_code in ['CA', 'NY']")
q, err := backend.Postgres{}.Compile(expr)
q.SQL    // (("credit_score" < $1) AND ("state_code" = ANY($2)))
q.Params // []any{int64(600), []any{"CA", "NY"}}
rows, err := db.Query(ctx, "SELECT id FROM applications WHERE "+q.SQL, q.Params.([]any)...)

// As a user types: check the text and get its type, or the error and where it is.
ty, err := engine.Validate("credit_score < 'x'") // err.(*amino.Error).Code == amino.CodeTypeMismatch
```

For repeated evaluation, `engine.Compile(rules, match)` returns a `*CompiledRules` with `Eval`, `EvalOne`, and `Outcomes`. A rule matches only when its outcome is true; a missing value makes the outcome unknown and a failed function an evaluation error, and `Outcomes` reports which. Match modes (`all`, `first`, `inverse`, `score`) are set with `*amino.MatchConfig` as documented in [`../docs/targets.md`](../docs/targets.md#match-modes).

Records are `map[string]any`. Values follow SPEC.md §8.1: any Go integer or float type is a number with the value it holds, a `json.Number` is the decimal number it holds, a map with string keys is an object, and a slice or array is an array. Numbers keep their exact values, so `int64(1) << 60` compares exactly with `1152921504606846976`. A value with no JSON form, such as a struct, does not conform to any type.

## Configuration

Everything is set at construction with options, and the engine is immutable and safe for concurrent use after that.

```go
engine, err := amino.LoadSchema(schemaText,
    amino.WithFunction("toxicity", func(args ...any) (any, error) { ... }),
    amino.WithType("sku", "Str", isSKU),
    amino.WithOperator(amino.OperatorDef{
        Keyword: "near", BindingPower: 40, InputTypes: []string{"Int", "Int"}, ReturnType: "Bool",
        Fn: func(args ...any) (any, error) { ... },
    }),
    amino.WithOperators("minimal"),            // or WithOperatorList("=", "!=")
    amino.WithDecisionsMode("strict"),         // default "loose"
    amino.WithMaxDepth(100), amino.WithMaxLength(10000),
)
```

The maximum depth can be at most 250. Each distinct binding power of an engine's operators adds a precedence level, and each level adds to the stack a nested expression needs, so the module supports 19 distinct binding powers, 15 beyond the built-in ones, and refuses more with `config`; every operator set it accepts supports the default depth of 100. Where wazero interprets the module, its interpreter's fixed number of call frames lowers that to 8 distinct binding powers and a maximum depth of 191 for the standard operators.

Functions, custom operators, and custom type validators receive values of their declared types: `int64`, `float64`, `string`, `bool`, `[]any`, or `map[string]any` for a struct, with `nil` for a missing field or an optional argument with no value. A callback may call the package again, even the same engine. A callback that panics fails its rule, and once the call into the package returns, the panic continues in the calling goroutine.

## Errors

A problem with schema text, expression text, a record, or how the package is called is an `*amino.Error` with a `Code` from SPEC.md §11, the byte `Offset` into the text it is about (or -1), and for strict record validation the `Field`. An application can map codes to messages or HTTP statuses without parsing text:

```go
var ae *amino.Error
if errors.As(err, &ae) {
    switch ae.Code {
    case amino.CodeUnknownField, amino.CodeTypeMismatch, amino.CodeSyntax: // user's mistake
    case amino.CodeDepthExceeded, amino.CodeLengthExceeded:               // limit hit
    }
}
```

Any other error wraps `amino.ErrCoreFailed`: the WebAssembly core itself failed, which is a bug in amino.

## Costs

The numbers come from `../rust/bench/go/bench.sh` on an Apple M2 Pro with Go 1.27, and are in `../rust/bench/results/go.json`, beside the pure Go version's.

- **Startup.** The first engine in a process compiles the WebAssembly module, which took 185 to 206 ms. Later engines take about 22 µs. Where wazero's compiler cannot run, on platforms other than amd64 and arm64 or where executable memory cannot be mapped, the package falls back to wazero's interpreter, which is much slower.
- **Size.** The module is 643 KB, 252 KB gzipped. A program that evaluates one rule is 5.8 MB stripped, against 2.4 MB with the pure Go version; most of the difference is wazero's compiler.
- **Memory.** Each evaluation runs in an instance of the module, which starts at 1.2 MB of memory and grows to fit the largest batch it has evaluated; it does not shrink. Goroutines evaluating at the same time use different instances, and the package keeps up to `GOMAXPROCS` of them idle, or 4 if that is more.
- **Speed.** Checking an expression as a user types took 0.9 µs a keystroke, against 4.0 µs. Evaluating one rule against 1,200 records took 2.2 ms, against 0.9 ms: records are copied into the module and validated there.

## Layout

```
*.go                package amino: options, engine, schema, expression tree, records, match modes
internal/core/      the embedded module, a pool of its instances, and the calls of its C ABI (rust/amino-ffi)
backend/            package backend: Dialect interface, shared compiler, Postgres, ClickHouse
conformance_test.go runs ../spec/conformance; a case marked "go: ..." is an expected failure here
```

## Develop

```bash
cd go
go test ./...
go vet ./... && gofmt -l .
```

Or `just test-go` from the repository root. After changing the Rust core, `just rust::build-go` rebuilds `internal/core/amino.wasm` with the toolchain `../rust/README.md` lists; the build is reproducible, and CI checks that the committed module matches. There is no live-database parity suite for this host yet; the SQL targets are held to Python's SQL by exact-string tests, and Python's parity suite holds that SQL to the databases. They emit a call to any declared function instead of refusing one not configured for SQL, as Python's do.
