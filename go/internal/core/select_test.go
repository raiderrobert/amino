package core

import (
	"context"
	"errors"
	"testing"

	"github.com/tetratelabs/wazero"
)

// kinds records which runtime configurations a loader was asked for, and fails or panics for the compiler.
type kinds struct {
	asked    []wazero.RuntimeConfig
	compiler func() error
}

func (k *kinds) load(ctx context.Context, config wazero.RuntimeConfig) (wazero.Runtime, wazero.CompiledModule, error) {
	k.asked = append(k.asked, config)
	if len(k.asked) == 1 && k.compiler != nil {
		if err := k.compiler(); err != nil {
			return nil, nil, err
		}
	}
	return load(ctx, wazero.NewRuntimeConfigInterpreter())
}

func TestTheRuntimeAndItsBudgetAreChosenTogether(t *testing.T) {
	ctx := context.Background()
	cases := []struct {
		name        string
		candidate   bool
		compiler    func() error
		asked       int
		interpreted bool
	}{
		{"the compiler compiles the module", true, nil, 1, false},
		{"the compiler cannot map executable memory", true, func() error { return errors.New("mmap: permission denied") }, 2, true},
		{"the compiler panics", true, func() error { panic("unsupported") }, 2, true},
		{"the platform has no compiler", false, nil, 1, true},
	}
	for _, c := range cases {
		t.Run(c.name, func(t *testing.T) {
			k := &kinds{compiler: c.compiler}
			guarded := func(ctx context.Context, config wazero.RuntimeConfig) (r wazero.Runtime, m wazero.CompiledModule, err error) {
				defer func() {
					if p := recover(); p != nil {
						err = errors.New("panicked")
					}
				}()
				return k.load(ctx, config)
			}
			r, compiled, interpreted, err := selectRuntime(ctx, c.candidate, guarded)
			if err != nil || r == nil || compiled == nil {
				t.Fatalf("no runtime: %v", err)
			}
			defer r.Close(ctx)
			if len(k.asked) != c.asked || interpreted != c.interpreted {
				t.Fatalf("asked %d times, interpreted %v", len(k.asked), interpreted)
			}
		})
	}
}

func TestTheChosenRuntimeDecidesTheBudget(t *testing.T) {
	interpreted, err := Interpreted()
	if err != nil {
		t.Fatal(err)
	}
	budget, err := NestingBudget()
	if err != nil {
		t.Fatal(err)
	}
	if interpreted != (budget == InterpreterNestingBudget) || (!interpreted && budget != 0) {
		t.Fatalf("interpreted %v, budget %d", interpreted, budget)
	}
	if !compilerCandidate() && !interpreted {
		t.Fatal("compiled on a platform wazero cannot compile on")
	}
}

func TestLoadTurnsAPanickingRuntimeIntoAnError(t *testing.T) {
	ctx := context.Background()
	_, _, err := load(ctx, nil)
	if err == nil {
		t.Fatal("no error")
	}
}
