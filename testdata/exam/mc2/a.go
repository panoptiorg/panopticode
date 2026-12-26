package mc2

import (
	"example.com/exam/api"
)

type box struct{ v string }
type w struct{ b *box }

func T_copyStruct() {
	b := &box{}
	x := w{b: b}
	y := x
	y.b.v = api.Remote()
	api.Log(nil, "s", b.v)
}

func T_fromSlice() {
	b := &box{}
	js := []w{{b: b}}
	j := js[0]
	j.b.v = api.Remote()
	api.Log(nil, "s", b.v)
}

func T_fromMap() {
	b := &box{}
	m := map[string]w{"a": {b: b}}
	j := m["a"]
	j.b.v = api.Remote()
	api.Log(nil, "s", b.v)
}
