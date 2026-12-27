package it5

import (
	"example.com/exam/api"
	"iter"
	"slices"
)

func collect(s iter.Seq[string]) []string {
	var out []string
	s(func(v string) bool { out = append(out, v); return true })
	return out
}

func seq(x string) iter.Seq[string] {
	return func(yield func(string) bool) { yield(x) }
}

func T_iterCalledByHand() {
	r := collect(seq(api.Remote()))
	api.Log(nil, "r", r)
}

func T_slicesValuesByHand() {
	r := collect(slices.Values([]string{api.Remote()}))
	api.Log(nil, "r", r)
}
