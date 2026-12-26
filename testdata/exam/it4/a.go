package it4

import (
	"example.com/exam/api"
	"iter"
)

func seq(x string) iter.Seq[string] {
	return func(yield func(string) bool) { yield(x) }
}

func lastOf(s iter.Seq[string]) string {
	o := ""
	for v := range s {
		o = v
	}
	return o
}

func T_iterParamAfterLoop() {
	r := lastOf(seq(api.Remote()))
	api.Log(nil, "r", r)
}
