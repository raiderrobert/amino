// Package amino is the Go host implementation of the amino expression language: a small, fixed grammar for
// conditions users write over a developer's data, checked against a schema and compiled to targets.
//
// The package runs amino's Rust core, the reference implementation of spec/SPEC.md, compiled to WebAssembly and
// embedded in the package, with wazero, a WebAssembly runtime written in Go. It needs no cgo.
//
// An Engine is built once from a schema and options and is then immutable and safe for concurrent use. Parse turns
// expression text into a typed Expression that any target can consume; Compile and Eval are the in-process target.
package amino

import (
	"fmt"
	"math"
	"runtime"
	"sort"
	"strings"
	"sync"
	"sync/atomic"

	"github.com/raiderrobert/amino/go/internal/core"
)

// Func implements a schema-declared function for evaluation. It receives one argument per declared parameter,
// each a value of the parameter's type, or nil for an optional parameter with no value: int64, float64, string,
// bool, []any, or map[string]any for a struct, with nil for a missing field. Its result is read as a value of the
// declared result type; nil is a missing value, and an error makes the outcome an evaluation error.
type Func func(args ...any) (any, error)

// Option configures LoadSchema.
type Option func(*config) error

type config struct {
	preset        string
	opList        []string
	hasList       bool
	operators     []OperatorDef
	types         []TypeDef
	funcs         map[string]Func
	decisionsMode string
	maxDepth      int
	maxLength     int
}

// WithOperators selects a built-in operator preset: "standard" (the default) or "minimal".
func WithOperators(preset string) Option {
	return func(c *config) error { c.preset = preset; return nil }
}

// WithOperatorList enables only the named built-in operators. and, or, and not are always enabled, and an unknown
// name is a config error.
func WithOperatorList(names ...string) Option {
	return func(c *config) error { c.opList, c.hasList = append([]string{}, names...), true; return nil }
}

// WithOperator registers a custom operator.
func WithOperator(def OperatorDef) Option {
	return func(c *config) error { c.operators = append(c.operators, def); return nil }
}

// WithType registers a custom type. Its name must not be a built-in type or an earlier custom type.
func WithType(name, base string, validator func(any) bool) Option {
	return func(c *config) error {
		c.types = append(c.types, TypeDef{Name: name, Base: base, Validator: validator})
		return nil
	}
}

// WithFunction supplies the implementation of a schema-declared function. One the schema does not declare is
// ignored.
func WithFunction(name string, fn Func) Option {
	return func(c *config) error { c.funcs[name] = fn; return nil }
}

// WithDecisionsMode sets how records that do not conform are handled (SPEC.md §8.5): "loose", the default, treats
// each field that does not conform as missing and reports a warning; "strict" rejects the record with
// record_validation.
func WithDecisionsMode(mode string) Option {
	return func(c *config) error {
		if mode != "strict" && mode != "loose" {
			return newError(CodeConfig, "decisions mode must be strict or loose, got %q", mode)
		}
		c.decisionsMode = mode
		return nil
	}
}

// WithMaxDepth caps expression nesting, as SPEC.md §6.6 counts it. Default 100, at most 250.
func WithMaxDepth(n int) Option { return func(c *config) error { c.maxDepth = n; return nil } }

// WithMaxLength caps expression length in bytes. Default 10000, at most 1000000.
func WithMaxLength(n int) Option { return func(c *config) error { c.maxLength = n; return nil } }

type callableKind int

const (
	validatorCallable callableKind = iota
	functionCallable
)

type callable struct {
	kind      callableKind
	validator func(any) bool
	fn        func(args ...any) (any, error)
}

// Engine holds a validated schema plus the registered types, operators, and functions an expression may use.
type Engine struct {
	id        uint64
	text      string
	spec      []byte
	maxLength uint32
	maxDepth  uint32
	strict    bool
	callables []callable
	operators []*OperatorDef
	bases     map[string]string
	declared  map[string]bool
	schema    *Schema
	export    string
}

var nextID atomic.Uint64

func limit(n, fallback int, what string) (uint32, error) {
	if n == 0 {
		return uint32(fallback), nil
	}
	if n < 0 || int64(n) > math.MaxUint32 {
		return 0, newError(CodeConfig, "%s must be a positive integer, got %d", what, n)
	}
	return uint32(n), nil
}

// LoadSchema parses and validates schema text (SPEC.md §5.8) and builds an Engine.
func LoadSchema(schemaText string, opts ...Option) (*Engine, error) {
	cfg := &config{funcs: map[string]Func{}, decisionsMode: "loose"}
	for _, o := range opts {
		if err := o(cfg); err != nil {
			return nil, err
		}
	}
	e := &Engine{id: nextID.Add(1), text: schemaText, strict: cfg.decisionsMode == "strict", bases: map[string]string{}}
	var err error
	if e.maxLength, err = limit(cfg.maxLength, 10000, "the maximum length"); err != nil {
		return nil, err
	}
	if e.maxDepth, err = limit(cfg.maxDepth, 100, "the maximum depth"); err != nil {
		return nil, err
	}
	if e.operators, err = resolveOperators(cfg.operators); err != nil {
		return nil, err
	}
	for _, t := range builtinTypes {
		e.bases[t] = "Str"
	}
	w := core.Writer{}
	w.Str(schemaText)
	for _, name := range cfg.opList {
		if name == "" || strings.Contains(name, "\n") {
			return nil, newError(CodeConfig, "unknown operator %q", name)
		}
	}
	switch {
	case cfg.hasList && len(cfg.opList) == 0:
		w.Str("\n")
	case cfg.hasList:
		w.Str("\n" + strings.Join(cfg.opList, "\n") + "\n")
	case cfg.preset == "":
		w.Str("standard")
	default:
		w.Str(cfg.preset)
	}
	names := make([]string, 0, len(cfg.funcs))
	for name, fn := range cfg.funcs {
		if fn != nil {
			names = append(names, name)
		}
	}
	sort.Strings(names)
	w.U32(uint32(len(cfg.types) + len(e.operators) + len(names)))
	add := func(c callable) int32 {
		e.callables = append(e.callables, c)
		return int32(len(e.callables) - 1)
	}
	for _, t := range cfg.types {
		w.U8('T')
		w.Str(t.Name)
		w.Str(t.Base)
		if t.Validator == nil {
			w.I32(-1)
		} else {
			w.I32(add(callable{kind: validatorCallable, validator: t.Validator}))
		}
		e.bases[t.Name] = t.Base
	}
	for _, op := range e.operators {
		w.U8('O')
		w.Str(op.Token())
		fixity := op.Associativity
		if op.Kind == "prefix" {
			fixity = "prefix"
		}
		w.Str(fixity)
		bp := op.BindingPower
		if bp <= 0 || int64(bp) > math.MaxUint32 {
			return nil, newError(CodeConfig, "operator %q needs a positive binding power", op.Token())
		}
		w.U32(uint32(bp))
		w.Str(op.ReturnType)
		if op.Fn == nil {
			w.I32(-1)
		} else {
			w.I32(add(callable{kind: functionCallable, fn: op.Fn}))
		}
		w.U32(uint32(len(op.InputTypes)))
		for _, t := range op.InputTypes {
			w.Str(t)
		}
	}
	for _, name := range names {
		w.U8('F')
		w.Str(name)
		w.I32(add(callable{kind: functionCallable, fn: cfg.funcs[name]}))
	}
	e.spec = w.Buf
	err = e.run(func(inst *core.Instance, h uint32) error {
		var err error
		if e.export, err = inst.Export(h); err != nil {
			return err
		}
		r, ce, err := inst.ParseSchema(schemaText)
		if err := result(ce, err); err != nil {
			return err
		}
		s, ok := decodeSchema(&r)
		if !ok {
			return core.ErrFailed
		}
		s.bases = e.bases
		e.schema = s
		e.declared = make(map[string]bool, len(s.Fields))
		for _, f := range s.Fields {
			e.declared[f.Name] = true
		}
		return nil
	})
	if err != nil {
		return nil, err
	}
	runtime.AddCleanup(e, core.ForgetEngine, e.id)
	return e, nil
}

// call is one call into an instance on behalf of an engine: it runs the engine's callables, and remembers a panic
// in one so that it can be raised again once the instance is back in the pool.
type call struct {
	engine   *Engine
	panicked any
	failed   bool
}

func (c *call) handle(index uint32, args []byte) (reply []byte, failed bool) {
	if c.failed {
		return []byte("an earlier callback panicked"), true
	}
	if int(index) >= len(c.engine.callables) {
		return []byte("no such callable"), true
	}
	defer func() {
		if p := recover(); p != nil {
			c.panicked, c.failed = p, true
			reply, failed = []byte(fmt.Sprintf("panic: %v", p)), true
		}
	}()
	r := core.NewReader(args)
	n := r.Len()
	values := make([]any, 0, n)
	for k := 0; k < n && !r.Err(); k++ {
		values = append(values, r.Value())
	}
	if r.Err() {
		return []byte("the arguments are malformed"), true
	}
	cb := c.engine.callables[index]
	if cb.kind == validatorCallable {
		if len(values) == 1 && cb.validator(values[0]) {
			return []byte{1}, false
		}
		return []byte{0}, false
	}
	v, err := cb.fn(values...)
	if err != nil {
		return []byte(err.Error()), true
	}
	w := encoder{strict: true}
	w.value(v)
	if w.err != nil {
		return []byte(fmt.Sprintf("returned a value with no JSON form: %T", v)), true
	}
	return w.buf, false
}

// run takes an instance, makes sure the engine is built in it, and calls f with the engine's handle there.
// A call that does not return normally, such as one a callback ended with runtime.Goexit, leaves the instance in the
// middle of the core's work, so it is discarded rather than reused.
func (e *Engine) run(f func(inst *core.Instance, handle uint32) error) error {
	inst, err := core.Acquire()
	if err != nil {
		return err
	}
	c := &call{engine: e}
	inst.Handler = c.handle
	returned := false
	defer func() {
		if !returned {
			core.Discard(inst)
		}
	}()
	err = func() error {
		h, ok := inst.Engine(e.id)
		if !ok {
			var ce *core.Error
			var budget uint32
			if core.Interpreted {
				budget = core.InterpreterNestingBudget
			}
			h, ce, err = inst.NewEngine(e.spec, e.maxLength, e.maxDepth, e.strict, uint32(e.id), budget)
			if err := result(ce, err); err != nil {
				return err
			}
			inst.SetEngine(e.id, h)
		}
		return f(inst, h)
	}()
	returned = true
	core.Release(inst)
	if c.panicked != nil {
		panic(c.panicked)
	}
	return err
}

// Schema returns the schema's declarations, read when the engine was built. Changing them changes neither the
// engine nor ExportSchema.
func (e *Engine) Schema() *Schema { return e.schema }

// ExportSchema returns the engine's schema as .amn text (SPEC.md §5.10): structs, then fields, then functions, one
// per line.
func (e *Engine) ExportSchema() string { return e.export }

// Validate parses and type-checks one expression and returns its result type (SPEC.md §7.6). It does less work than
// Parse, for checking text as a user types it.
func (e *Engine) Validate(text string) (string, error) {
	var ty string
	err := e.run(func(inst *core.Instance, h uint32) error {
		var ce *core.Error
		var err error
		ty, ce, err = inst.Check(h, text)
		return result(ce, err)
	})
	return ty, err
}

// Expression is a parsed, type-checked expression ready for any target.
type Expression struct {
	Root   Node
	Type   string // the root's type: "Bool" for a predicate
	engine *Engine
}

// Schema returns the declarations of the schema the expression was parsed against.
func (x *Expression) Schema() *Schema { return x.engine.Schema() }

// BaseType reduces a type name to its primitive: "email" -> "Str". Primitives and list types return themselves, as
// do other names.
func (x *Expression) BaseType(name string) string {
	if b, ok := x.engine.bases[name]; ok {
		return b
	}
	return name
}

// Parse parses and type-checks one expression, and returns its checked tree.
func (e *Engine) Parse(text string) (*Expression, error) {
	var x *Expression
	err := e.run(func(inst *core.Instance, h uint32) error {
		r, ce, err := inst.Tree(h, text)
		if err := result(ce, err); err != nil {
			return err
		}
		ty := r.Str()
		root, ok := buildTree(&r, e.operators)
		if !ok {
			return core.ErrFailed
		}
		x = &Expression{Root: root, Type: ty, engine: e}
		return nil
	})
	return x, err
}

// Rule is one expression in a rule set for the in-process target.
type Rule struct {
	ID   string
	Expr string
	Meta map[string]any // e.g. {"ordering": 1} for first-match mode
}

type compiledRule struct {
	id   string
	expr string
	meta map[string]any
}

// CompiledRules is a rule set compiled once for repeated evaluation. It is immutable and safe for concurrent use;
// to change rules, compile again.
type CompiledRules struct {
	engine *Engine
	id     uint64
	rules  []compiledRule
	cfg    MatchConfig
}

// Compile parses every rule and returns a reusable rule set. Only a Bool rule can match (SPEC.md §9.8), so a rule
// of another type is a type_mismatch error, except in score mode, where an Int or Float rule adds its value.
func (e *Engine) Compile(rules []Rule, match *MatchConfig) (*CompiledRules, error) {
	c := &CompiledRules{engine: e, id: nextID.Add(1)}
	if match != nil {
		c.cfg = *match
	}
	switch c.cfg.Mode {
	case "", "all", "first", "inverse", "score":
	default:
		return nil, newError(CodeConfig, "unknown match mode %q", c.cfg.Mode)
	}
	score := c.cfg.Mode == "score"
	seen := map[string]bool{}
	err := e.run(func(inst *core.Instance, h uint32) error {
		handles := make([]uint32, 0, len(rules))
		fail := func(err error) error {
			for _, r := range handles {
				inst.FreeRule(r)
			}
			return err
		}
		for _, r := range rules {
			if seen[r.ID] {
				return fail(newError(CodeConfig, "duplicate rule id %q", r.ID))
			}
			seen[r.ID] = true
			rh, ty, condition, ce, err := inst.Compile(h, r.Expr)
			if err := result(ce, err); err != nil {
				return fail(err)
			}
			handles = append(handles, rh)
			numeric := ty == "Int" || ty == "Float" || e.bases[ty] == "Int" || e.bases[ty] == "Float"
			if !condition && !(score && numeric) {
				want := "Bool"
				if score {
					want = "Bool, Int, or Float"
				}
				return fail(newError(CodeTypeMismatch, "rule %q has type %s, and a rule here must be %s", r.ID, ty, want))
			}
			c.rules = append(c.rules, compiledRule{id: r.ID, expr: r.Expr, meta: r.Meta})
		}
		inst.SetRules(c.id, handles)
		return nil
	})
	if err != nil {
		return nil, err
	}
	runtime.AddCleanup(c, core.ForgetRules, c.id)
	return c, nil
}

// Eval compiles and evaluates in one call.
func (e *Engine) Eval(rules []Rule, decision map[string]any, match *MatchConfig) (MatchResult, error) {
	c, err := e.Compile(rules, match)
	if err != nil {
		return MatchResult{}, err
	}
	return c.EvalOne(decision)
}

// OutcomeKind says what decided an expression's outcome (SPEC.md §9.7).
type OutcomeKind int

const (
	// OutcomeValue is a value: bool, int64, float64, or string.
	OutcomeValue OutcomeKind = iota
	// OutcomeUnknown means a value the expression needs is missing.
	OutcomeUnknown
	// OutcomeError means an evaluation error, such as a function that failed.
	OutcomeError
)

// Outcome is one rule's outcome for one record.
type Outcome struct {
	Kind    OutcomeKind
	Value   any    // for OutcomeValue
	Message string // for OutcomeError; not normative
}

// evaluation is what the core reported for a batch of records.
type evaluation struct {
	warnings [][]string
	outcomes [][]Outcome // per rule, per record
}

var buffers = sync.Pool{New: func() any { return new(encoder) }}

func (c *CompiledRules) evaluate(decisions []map[string]any) (evaluation, error) {
	e := c.engine
	declared := e.declared
	w := buffers.Get().(*encoder)
	defer func() {
		if cap(w.buf) <= 1<<22 {
			buffers.Put(w)
		}
	}()
	w.buf, w.path, w.strict, w.err = w.buf[:0], w.path[:0], false, nil
	w.records(decisions, declared)
	var out evaluation
	err := e.run(func(inst *core.Instance, h uint32) error {
		handles, ok := inst.Rules(c.id)
		if !ok {
			handles = make([]uint32, 0, len(c.rules))
			for _, r := range c.rules {
				rh, _, _, ce, err := inst.Compile(h, r.expr)
				if err := result(ce, err); err != nil {
					for _, done := range handles {
						inst.FreeRule(done)
					}
					return err
				}
				handles = append(handles, rh)
			}
			inst.SetRules(c.id, handles)
		}
		r, ce, err := inst.Eval(h, handles, w.buf)
		if err := result(ce, err); err != nil {
			return err
		}
		n := r.Len()
		out.warnings = make([][]string, len(decisions))
		out.outcomes = make([][]Outcome, len(handles))
		for i := range handles {
			out.outcomes[i] = make([]Outcome, len(decisions))
		}
		for k := 0; k < n && k < len(decisions) && !r.Err(); k++ {
			if r.U8() != 0 {
				message, paths := r.Str(), r.Strs()
				field := ""
				if len(paths) > 0 {
					field = paths[0]
				}
				return &Error{Code: CodeRecordValidation, Message: message, Field: field, Offset: -1}
			}
			out.warnings[k] = r.Strs()
			for i := range handles {
				out.outcomes[i][k] = readOutcome(&r)
			}
		}
		if r.Err() || n != len(decisions) {
			return core.ErrFailed
		}
		return nil
	})
	return out, err
}

func readOutcome(r *core.Reader) Outcome {
	switch r.U8() {
	case 0:
		return Outcome{Kind: OutcomeValue, Value: false}
	case 1:
		return Outcome{Kind: OutcomeValue, Value: true}
	case 2:
		return Outcome{Kind: OutcomeValue, Value: r.I64()}
	case 3:
		return Outcome{Kind: OutcomeValue, Value: r.F64()}
	case 4:
		return Outcome{Kind: OutcomeValue, Value: r.Str()}
	case 5:
		return Outcome{Kind: OutcomeUnknown}
	case 6:
		return Outcome{Kind: OutcomeError, Message: r.Str()}
	default:
		return Outcome{Kind: OutcomeError, Message: r.Str()}
	}
}

// EvalOne evaluates the rule set against one record. An error is returned only for a record strict mode rejects; a
// rule whose outcome is unknown or an evaluation error does not match.
func (c *CompiledRules) EvalOne(decision map[string]any) (MatchResult, error) {
	results, err := c.Eval([]map[string]any{decision})
	if err != nil {
		return MatchResult{}, err
	}
	return results[0], nil
}

// Eval evaluates the rule set against many records, validating each once.
func (c *CompiledRules) Eval(decisions []map[string]any) ([]MatchResult, error) {
	ev, err := c.evaluate(decisions)
	if err != nil {
		return nil, err
	}
	out := make([]MatchResult, len(decisions))
	for k, d := range decisions {
		var id any
		if d != nil {
			id = d["id"]
		}
		out[k] = c.match(id, ev, k)
	}
	return out, nil
}

// Outcomes reports each rule's outcome for each record (SPEC.md §9.7): one map per record, from rule id to outcome.
// Like Eval, it returns an error for a record strict mode rejects.
func (c *CompiledRules) Outcomes(decisions []map[string]any) ([]map[string]Outcome, error) {
	ev, err := c.evaluate(decisions)
	if err != nil {
		return nil, err
	}
	out := make([]map[string]Outcome, len(decisions))
	for k := range decisions {
		m := make(map[string]Outcome, len(c.rules))
		for i, r := range c.rules {
			m[r.id] = ev.outcomes[i][k]
		}
		out[k] = m
	}
	return out, nil
}
