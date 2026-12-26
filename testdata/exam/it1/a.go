package it1

import (
	"example.com/exam/api"
	"iter"
)

func seq(x string) iter.Seq[string] {
	return func(yield func(string) bool) { yield(x) }
}

func firstOf(s iter.Seq[string]) string {
	for v := range s {
		return v
	}
	return ""
}

func T_iterParamReturn() {
	r := firstOf(seq(api.Remote()))
	api.Log(nil, "r", r)
}
