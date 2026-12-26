package it2

import (
	"example.com/exam/api"
	"iter"
)

func seq(x string) iter.Seq[string] {
	return func(yield func(string) bool) { yield(x) }
}

func drain(s iter.Seq[string]) {
	for v := range s {
		api.Log(nil, "v", v)
	}
}

func T_iterParamDrain() { drain(seq(api.Remote())) }
