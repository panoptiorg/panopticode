package ty1

import (
	"example.com/exam/api"
)

type names []string
type dict map[string]string
type text string

func setN(n names, v string)    { n[0] = v }
func setL(n []string, v string) { n[0] = v }

func T_namedToUnnamed() {
	n := make(names, 1)
	setL(n, api.Remote())
	api.Log(nil, "n", n)
}

func T_unnamedToNamed() {
	n := make([]string, 1)
	setN(n, api.Remote())
	api.Log(nil, "n", n)
}

func T_convertMap() {
	m := map[string]string{}
	d := dict(m)
	d["k"] = api.Remote()
	api.Log(nil, "m", m)
}

func T_convertString() {
	s := text(api.Remote())
	api.Log(nil, "s", string(s))
}

type a struct{ v string }
type b struct{ v string }

func T_convertStructPtr() {
	x := &a{}
	y := (*b)(x)
	y.v = api.Remote()
	api.Log(nil, "x", x.v)
}

func T_convertStructVal() {
	x := a{v: api.Remote()}
	y := b(x)
	api.Log(nil, "y", y.v)
}
