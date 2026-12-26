package ar1

import (
	"example.com/exam/api"
)

func T_arrParamLog() {
	a := [1]string{api.Remote()}
	show(a)
}

func show(a [1]string) { api.Log(nil, "a", a) }

type id [4]byte

type rec struct{ tags [2]string }

func T_arrFieldCopy() {
	r := rec{}
	r.tags[0] = api.Remote()
	t := r.tags
	api.Log(nil, "t", t)
}

func T_arrFieldInStruct() {
	r := rec{tags: [2]string{api.Remote()}}
	api.Log(nil, "r", r)
}

func T_arrIndex() {
	a := [2]string{api.Remote()}
	s := a[0]
	api.Log(nil, "s", s)
}

func T_arrOfStruct() {
	a := [1]rec{}
	a[0].tags[0] = api.Remote()
	api.Log(nil, "a", a)
}

func T_mapArrayKey() {
	m := map[[1]string]string{{api.Remote()}: "v"}
	for k := range m {
		api.Log(nil, "k", k)
	}
}
