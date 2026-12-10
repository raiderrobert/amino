// Package core runs amino's Rust core, compiled to WebAssembly by rust/amino-ffi, with wazero. It holds the module,
// a pool of module instances, and the calls of the module's C ABI; package amino builds the public API on top.
//
// An instance runs one call at a time, so callers take one from the pool with Acquire and give it back with Release,
// or with Discard when the call did not return normally. Each instance keeps its own copy of every engine and rule
// set used in it, built on first use, which lets goroutines evaluate the same engine at once in different
// instances. The pool records which instances hold a copy of what, so that when an engine or rule set is garbage
// collected only those instances free it: an idle one at once, a busy one when it is released. Callbacks into Go
// reach the instance's Handler; a callback that calls amino again takes another instance.
package core

import (
	"context"
	_ "embed"
	"errors"
	"fmt"
	"runtime"
	"sync"
	"sync/atomic"

	"github.com/tetratelabs/wazero"
	"github.com/tetratelabs/wazero/api"
	"golang.org/x/sys/cpu"
)

//go:embed amino.wasm
var module []byte

// Error is an error the core reported: a code from SPEC.md §11, the byte offset into the text it is about or -1,
// and a message.
type Error struct {
	Code    string
	Offset  int
	Message string
}

// ErrFailed wraps a failure of the WebAssembly module itself, such as a trap. It means a bug in the core, not a
// problem with the input. The instance it happened in is discarded.
var ErrFailed = errors.New("amino: the core failed")

// Handler runs callable index of the engine the call is for, with the arguments the module wrote, and returns the
// reply and whether the callable failed.
type Handler func(index uint32, args []byte) (reply []byte, failed bool)

type ctxKey struct{}

var (
	setup struct {
		once        sync.Once
		runtime     wazero.Runtime
		compiled    wazero.CompiledModule
		interpreted bool
		err         error
	}
	pool struct {
		sync.Mutex
		idle []*Instance
		live int
		// The instances that hold a copy of each engine and rule set, by number.
		engineOwners map[uint64]map[*Instance]struct{}
		ruleOwners   map[uint64]map[*Instance]struct{}
	}
	// fault, when set, makes calls into instances fail, for tests.
	fault atomic.Pointer[func(name string) error]
)

func start() error {
	setup.once.Do(func() {
		ctx := context.Background()
		r, compiled, interpreted, err := selectRuntime(ctx, compilerCandidate(), load)
		if err != nil {
			setup.err = fmt.Errorf("%w: %v", ErrFailed, err)
			return
		}
		setup.runtime, setup.compiled, setup.interpreted = r, compiled, interpreted
		pool.engineOwners = map[uint64]map[*Instance]struct{}{}
		pool.ruleOwners = map[uint64]map[*Instance]struct{}{}
	})
	return setup.err
}

// compilerCandidate reports whether wazero's compiler may run here, by the platform checks wazero makes before it
// compiles: the operating system, the architecture, and on amd64 the SSE4.1 instructions. wazero also needs to map
// executable memory, which only trying shows.
func compilerCandidate() bool {
	switch runtime.GOOS {
	case "linux", "darwin", "freebsd", "netbsd", "windows":
		if runtime.GOARCH == "arm64" {
			return true
		}
		fallthrough
	case "dragonfly", "solaris", "illumos":
		return runtime.GOARCH == "amd64" && cpu.X86.HasSSE41
	}
	return false
}

// loader makes a runtime with config and compiles the module in it.
type loader func(ctx context.Context, config wazero.RuntimeConfig) (wazero.Runtime, wazero.CompiledModule, error)

// selectRuntime picks the runtime and how much stack engines in it may need as one choice: the compiler when it may
// run here and compiles the module, and otherwise the interpreter, whose fixed number of call frames needs the
// smaller nesting budget. It reports whether it chose the interpreter.
func selectRuntime(ctx context.Context, candidate bool, load loader) (wazero.Runtime, wazero.CompiledModule, bool, error) {
	if candidate {
		if r, compiled, err := load(ctx, wazero.NewRuntimeConfigCompiler()); err == nil {
			return r, compiled, false, nil
		}
	}
	r, compiled, err := load(ctx, wazero.NewRuntimeConfigInterpreter())
	return r, compiled, true, err
}

// load makes a runtime with config, with the host functions the module imports, and compiles the module. A
// compiler that panics, as wazero's does where it cannot run, or that cannot compile, is an error.
func load(ctx context.Context, config wazero.RuntimeConfig) (r wazero.Runtime, compiled wazero.CompiledModule, err error) {
	defer func() {
		if p := recover(); p != nil {
			if r != nil {
				_ = r.Close(ctx)
			}
			r, compiled, err = nil, nil, fmt.Errorf("the runtime failed: %v", p)
		}
	}()
	r = wazero.NewRuntimeWithConfig(ctx, config)
	_, err = r.NewHostModuleBuilder("amino").
		NewFunctionBuilder().
		WithGoModuleFunction(api.GoModuleFunc(hostCall), []api.ValueType{api.ValueTypeI32, api.ValueTypeI32, api.ValueTypeI32, api.ValueTypeI32}, []api.ValueType{api.ValueTypeI32}).
		Export("call").
		NewFunctionBuilder().
		WithGoModuleFunction(api.GoModuleFunc(hostReply), []api.ValueType{api.ValueTypeI32}, nil).
		Export("reply").
		Instantiate(ctx)
	if err == nil {
		compiled, err = r.CompileModule(ctx, module)
	}
	if err != nil {
		_ = r.Close(ctx)
		return nil, nil, err
	}
	return r, compiled, nil
}

const failedBit = 0x8000_0000

func hostCall(ctx context.Context, m api.Module, stack []uint64) {
	inst, _ := ctx.Value(ctxKey{}).(*Instance)
	if inst == nil {
		stack[0] = failedBit
		return
	}
	index, ptr, n := uint32(stack[1]), uint32(stack[2]), uint32(stack[3])
	if inst.Handler == nil {
		inst.setReply([]byte("no callback handler is set"))
		stack[0] = failedBit | uint64(len(inst.reply))
		return
	}
	args, ok := m.Memory().Read(ptr, n)
	if !ok {
		inst.setReply([]byte("the arguments are out of range"))
		stack[0] = failedBit | uint64(len(inst.reply))
		return
	}
	reply, failed := inst.Handler(index, args)
	inst.setReply(reply)
	status := uint64(len(reply))
	if failed {
		status |= failedBit
	}
	stack[0] = status
}

func hostReply(ctx context.Context, m api.Module, stack []uint64) {
	inst, _ := ctx.Value(ctxKey{}).(*Instance)
	if inst != nil && len(inst.reply) > 0 {
		m.Memory().Write(uint32(stack[0]), inst.reply)
	}
}

// Instance is one instance of the module. Only the goroutine that acquired it may use it.
type Instance struct {
	mod     api.Module
	mem     api.Memory
	ctx     context.Context
	fn      map[string]api.Function
	stack   []uint64
	reply   []byte
	inAddr  uint32
	inLen   uint32
	broken  bool
	engines map[uint64]uint32
	rules   map[uint64][]uint32
	idle    bool
	// Engines and rule sets this instance holds that were garbage collected while it was in use, freed when it is
	// released. Guarded by pool.
	deadEngines []uint64
	deadRules   []uint64

	// Handler runs callbacks during a call. The caller sets it before calling and clears it after.
	Handler Handler
}

func (i *Instance) setReply(b []byte) {
	i.reply = append(i.reply[:0], b...)
}

func newInstance() (*Instance, error) {
	if err := start(); err != nil {
		return nil, err
	}
	inst := &Instance{fn: map[string]api.Function{}, stack: make([]uint64, 8), engines: map[uint64]uint32{}, rules: map[uint64][]uint32{}}
	inst.ctx = context.WithValue(context.Background(), ctxKey{}, inst)
	mod, err := setup.runtime.InstantiateModule(inst.ctx, setup.compiled, wazero.NewModuleConfig().WithName(""))
	if err != nil {
		return nil, fmt.Errorf("%w: %v", ErrFailed, err)
	}
	inst.mod, inst.mem = mod, mod.Memory()
	for _, name := range []string{"amino_reserve", "amino_language_version", "amino_parse_schema", "amino_engine_new", "amino_engine_free", "amino_check", "amino_tree", "amino_export", "amino_compile", "amino_rule_free", "amino_eval"} {
		f := mod.ExportedFunction(name)
		if f == nil {
			_ = mod.Close(context.Background())
			return nil, fmt.Errorf("%w: the module does not export %s", ErrFailed, name)
		}
		inst.fn[name] = f
	}
	return inst, nil
}

// Acquire takes an instance from the pool, or makes one.
func Acquire() (*Instance, error) {
	if err := start(); err != nil {
		return nil, err
	}
	pool.Lock()
	var inst *Instance
	if n := len(pool.idle); n > 0 {
		inst = pool.idle[n-1]
		pool.idle = pool.idle[:n-1]
		inst.idle = false
	}
	pool.Unlock()
	if inst != nil {
		return inst, nil
	}
	inst, err := newInstance()
	if err != nil {
		return nil, err
	}
	pool.Lock()
	pool.live++
	pool.Unlock()
	return inst, nil
}

// reap frees the engines and rule sets that were garbage collected.
func (i *Instance) reap(engines, rules []uint64) {
	for _, id := range rules {
		for _, h := range i.rules[id] {
			i.void("amino_rule_free", uint64(h))
		}
		delete(i.rules, id)
	}
	for _, id := range engines {
		if h, ok := i.engines[id]; ok {
			i.void("amino_engine_free", uint64(h))
			delete(i.engines, id)
		}
	}
}

// Release gives an instance back to the pool, after freeing what was garbage collected while it was in use. A broken
// instance, or one beyond the number the pool keeps idle, is closed.
func Release(inst *Instance) {
	inst.Handler = nil
	for {
		pool.Lock()
		engines, rules := inst.deadEngines, inst.deadRules
		inst.deadEngines, inst.deadRules = nil, nil
		if len(engines) == 0 && len(rules) == 0 {
			if !inst.broken && len(pool.idle) < max(4, runtime.GOMAXPROCS(0)) {
				inst.idle = true
				pool.idle = append(pool.idle, inst)
				pool.Unlock()
				return
			}
			pool.Unlock()
			Discard(inst)
			return
		}
		pool.Unlock()
		inst.reap(engines, rules)
	}
}

// Discard closes an instance instead of giving it back, such as one whose call did not return normally.
func Discard(inst *Instance) {
	inst.Handler = nil
	pool.Lock()
	for id := range inst.engines {
		delete(pool.engineOwners[id], inst)
		if len(pool.engineOwners[id]) == 0 {
			delete(pool.engineOwners, id)
		}
	}
	for id := range inst.rules {
		delete(pool.ruleOwners[id], inst)
		if len(pool.ruleOwners[id]) == 0 {
			delete(pool.ruleOwners, id)
		}
	}
	inst.deadEngines, inst.deadRules = nil, nil
	pool.live--
	pool.Unlock()
	_ = inst.mod.Close(context.Background())
}

// forget hands each instance that holds a copy of the object numbered id the job of freeing it, and frees it at
// once in the idle ones.
func forget(owners map[uint64]map[*Instance]struct{}, id uint64, add func(inst *Instance)) {
	pool.Lock()
	held := owners[id]
	delete(owners, id)
	var idle []*Instance
	for inst := range held {
		add(inst)
		if inst.idle {
			idle = append(idle, inst)
		}
	}
	if len(idle) > 0 {
		kept := pool.idle[:0]
		for _, inst := range pool.idle {
			if !contains(idle, inst) {
				kept = append(kept, inst)
			}
		}
		pool.idle = kept
		for _, inst := range idle {
			inst.idle = false
		}
	}
	pool.Unlock()
	for _, inst := range idle {
		Release(inst)
	}
}

func contains(list []*Instance, inst *Instance) bool {
	for _, x := range list {
		if x == inst {
			return true
		}
	}
	return false
}

// ForgetEngine frees the engine numbered id in every instance that holds a copy of it.
func ForgetEngine(id uint64) {
	forget(pool.engineOwners, id, func(inst *Instance) { inst.deadEngines = append(inst.deadEngines, id) })
}

// ForgetRules frees the rule set numbered id in every instance that holds a copy of it.
func ForgetRules(id uint64) {
	forget(pool.ruleOwners, id, func(inst *Instance) { inst.deadRules = append(inst.deadRules, id) })
}

// Stats reports, for tests, how many engines and rule sets the idle instances hold, how many garbage collected ones
// they have yet to free, and how many instances are open.
func Stats() (engines, rules, pending, live int) {
	pool.Lock()
	defer pool.Unlock()
	for _, inst := range pool.idle {
		engines += len(inst.engines)
		rules += len(inst.rules)
		pending += len(inst.deadEngines) + len(inst.deadRules)
	}
	return engines, rules, pending, pool.live
}

// SetFault makes every later call into an instance fail with what f returns for the function's name, until f
// returns nil or SetFault(nil) is called. It is for tests.
func SetFault(f func(name string) error) {
	if f == nil {
		fault.Store(nil)
		return
	}
	fault.Store(&f)
}

// Engine returns this instance's handle for the engine numbered id.
func (i *Instance) Engine(id uint64) (uint32, bool) {
	h, ok := i.engines[id]
	return h, ok
}

// SetEngine records this instance's handle for the engine numbered id.
func (i *Instance) SetEngine(id uint64, handle uint32) {
	i.engines[id] = handle
	own(pool.engineOwners, id, i)
}

func own(owners map[uint64]map[*Instance]struct{}, id uint64, inst *Instance) {
	pool.Lock()
	if owners[id] == nil {
		owners[id] = map[*Instance]struct{}{}
	}
	owners[id][inst] = struct{}{}
	pool.Unlock()
}

// Rules returns this instance's handles for the rule set numbered id.
func (i *Instance) Rules(id uint64) ([]uint32, bool) {
	h, ok := i.rules[id]
	return h, ok
}

// SetRules records this instance's handles for the rule set numbered id.
func (i *Instance) SetRules(id uint64, handles []uint32) {
	i.rules[id] = handles
	own(pool.ruleOwners, id, i)
}

func (i *Instance) fail(err error) error {
	i.broken = true
	return fmt.Errorf("%w: %v", ErrFailed, err)
}

func (i *Instance) void(name string, params ...uint64) {
	copy(i.stack, params)
	if err := i.fn[name].CallWithStack(i.ctx, i.stack); err != nil {
		_ = i.fail(err)
	}
}

// input writes the input of the next call into the module's input buffer.
func (i *Instance) input(parts ...[]byte) (uint32, error) {
	n := 0
	for _, p := range parts {
		n += len(p)
	}
	if uint32(n) > i.inLen || i.inLen == 0 {
		i.stack[0] = uint64(n)
		if err := i.fn["amino_reserve"].CallWithStack(i.ctx, i.stack); err != nil {
			return 0, i.fail(err)
		}
		i.inAddr, i.inLen = uint32(i.stack[0]), uint32(n)
	}
	at := i.inAddr
	for _, p := range parts {
		if !i.mem.Write(at, p) {
			return 0, i.fail(errors.New("the input is out of range"))
		}
		at += uint32(len(p))
	}
	return uint32(n), nil
}

// call runs a function that returns a result, and returns the result's data, which stays valid until the next
// call into the instance, or the error the core reported.
func (i *Instance) call(name string, params ...uint64) (Reader, *Error, error) {
	if f := fault.Load(); f != nil {
		if err := (*f)(name); err != nil {
			return Reader{}, nil, i.fail(err)
		}
	}
	copy(i.stack, params)
	if err := i.fn[name].CallWithStack(i.ctx, i.stack); err != nil {
		return Reader{}, nil, i.fail(err)
	}
	packed := i.stack[0]
	data, ok := i.mem.Read(uint32(packed>>32), uint32(packed))
	if !ok || len(data) == 0 {
		return Reader{}, nil, i.fail(errors.New("the result is out of range"))
	}
	r := Reader{data: data[1:]}
	if data[0] == 0 {
		return r, nil, nil
	}
	e := &Error{Code: r.Str(), Offset: int(r.I64()), Message: r.Str()}
	if r.Err() {
		return Reader{}, nil, i.fail(errors.New("the error is malformed"))
	}
	return Reader{}, e, nil
}

// LanguageVersion returns the version of SPEC.md the core follows.
func (i *Instance) LanguageVersion() (string, error) {
	r, _, err := i.call("amino_language_version")
	if err != nil {
		return "", err
	}
	return r.Str(), nil
}

// ParseSchema parses schema text without validating it, and returns the declarations as amino_parse_schema writes
// them.
func (i *Instance) ParseSchema(text string) (Reader, *Error, error) {
	n, err := i.input([]byte(text))
	if err != nil {
		return Reader{}, nil, err
	}
	return i.call("amino_parse_schema", uint64(n))
}

// Interpreted reports whether the module runs in wazero's interpreter rather than compiled, as chosen when the
// first instance was made.
func Interpreted() (bool, error) {
	if err := start(); err != nil {
		return false, err
	}
	return setup.interpreted, nil
}

// InterpreterNestingBudget is the stack an engine may need in wazero's interpreter, in the units of
// amino_engine_new's nesting budget. The interpreter allows 2,000 call frames, however small, and the worst
// expression shape measured overflowed them at about 3,200 units, with the standard operators at a depth of 225.
// This is about 85% of that, the least that gives 8 distinct binding powers the default maximum depth, as SPEC.md
// §6.6 requires; the standard operators fit a maximum depth of 191.
const InterpreterNestingBudget = 2700

// NestingBudget is the nesting budget engines need where the module runs, or 0 for the core's own.
func NestingBudget() (uint32, error) {
	interpreted, err := Interpreted()
	if err != nil || !interpreted {
		return 0, err
	}
	return InterpreterNestingBudget, nil
}

// NewEngine builds an engine from the input amino_engine_new reads, and returns its handle. A nesting budget other
// than 0 refuses an engine that needs more stack than that.
func (i *Instance) NewEngine(input []byte, maxLength, maxDepth uint32, strict bool, id, nestingBudget uint32) (uint32, *Error, error) {
	n, err := i.input(input)
	if err != nil {
		return 0, nil, err
	}
	s := uint64(0)
	if strict {
		s = 1
	}
	r, e, err := i.call("amino_engine_new", uint64(n), uint64(maxLength), uint64(maxDepth), s, uint64(id), uint64(nestingBudget))
	if err != nil || e != nil {
		return 0, e, err
	}
	return r.U32(), nil, nil
}

// Check parses and type-checks expression text, and returns its result type name.
func (i *Instance) Check(engine uint32, text string) (string, *Error, error) {
	n, err := i.input([]byte(text))
	if err != nil {
		return "", nil, err
	}
	r, e, err := i.call("amino_check", uint64(engine), uint64(n))
	if err != nil || e != nil {
		return "", e, err
	}
	return r.Str(), nil, nil
}

// Tree parses and type-checks expression text, and returns its result type and checked tree as amino_tree writes
// them.
func (i *Instance) Tree(engine uint32, text string) (Reader, *Error, error) {
	n, err := i.input([]byte(text))
	if err != nil {
		return Reader{}, nil, err
	}
	return i.call("amino_tree", uint64(engine), uint64(n))
}

// Export returns the engine's schema as schema text.
func (i *Instance) Export(engine uint32) (string, error) {
	r, e, err := i.call("amino_export", uint64(engine))
	if err != nil {
		return "", err
	}
	if e != nil {
		return "", i.fail(errors.New(e.Message))
	}
	return r.Str(), nil
}

// Compile compiles expression text and returns the rule's handle, its result type name, and whether that is Bool.
func (i *Instance) Compile(engine uint32, text string) (uint32, string, bool, *Error, error) {
	n, err := i.input([]byte(text))
	if err != nil {
		return 0, "", false, nil, err
	}
	r, e, err := i.call("amino_compile", uint64(engine), uint64(n))
	if err != nil || e != nil {
		return 0, "", false, e, err
	}
	return r.U32(), r.Str(), r.U8() == 1, nil, nil
}

// FreeRule releases a compiled rule.
func (i *Instance) FreeRule(handle uint32) { i.void("amino_rule_free", uint64(handle)) }

// Eval validates records, given as a list of values, and evaluates rules against them. It returns the reports and
// outcomes as amino_eval writes them.
func (i *Instance) Eval(engine uint32, rules []uint32, records []byte) (Reader, *Error, error) {
	handles := make([]byte, 4*len(rules))
	for k, h := range rules {
		handles[4*k], handles[4*k+1], handles[4*k+2], handles[4*k+3] = byte(h), byte(h>>8), byte(h>>16), byte(h>>24)
	}
	n, err := i.input(handles, records)
	if err != nil {
		return Reader{}, nil, err
	}
	return i.call("amino_eval", uint64(engine), uint64(n), uint64(len(rules)))
}
