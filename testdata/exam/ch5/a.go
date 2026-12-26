package ch5

import (
	"example.com/exam/api"
)

type names []string

func T_localNamedWrite() {
	n := make(names, 1)
	var l []string = n
	l[0] = api.Remote()
	api.Log(nil, "n", n[0])
}

func T_localUnnamedWrite() {
	l := make([]string, 1)
	n := names(l)
	n[0] = api.Remote()
	api.Log(nil, "l", l[0])
}

type A struct{ V, W string }
type B A

func T_structConvField() {
	x := A{V: api.Remote(), W: "w"}
	y := B(x)
	api.Log(nil, "v", y.V)
	api.Log(nil, "w", y.W)
}

type dto struct {
	V string `json:"v"`
}
type model struct{ V string }

func toModel(d dto) model { return model(d) }

func T_dtoConversion() {
	m := toModel(dto{V: api.Remote()})
	api.Log(nil, "v", m.V)
}

func T_dtoConversionWhole() {
	m := toModel(dto{V: api.Remote()})
	api.Log(nil, "m", m)
}

type ptrS *A

func T_namedPtr() {
	x := &A{}
	var p ptrS = x
	p.V = api.Remote()
	api.Log(nil, "x", x.V)
}
