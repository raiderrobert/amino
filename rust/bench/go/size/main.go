// Command size is the smallest program that uses the package to evaluate: bench.sh measures its binary.
package main

import (
	"fmt"

	amino "github.com/raiderrobert/amino/go"
)

func main() {
	e, err := amino.LoadSchema("score: Int")
	if err != nil {
		panic(err)
	}
	r, err := e.Eval([]amino.Rule{{ID: "r", Expr: "score > 1"}}, map[string]any{"score": 2}, nil)
	fmt.Println(r.Matched, err)
}
