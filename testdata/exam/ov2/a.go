package ov2

import (
	"example.com/exam/api"
)

type u struct{ name string }

func (x u) with(n string) u { x.name = n; return x }

func T_withOverwrite() {
	a := u{}.with(api.Remote())
	b := a.with("final")
	api.Log(nil, "b", b)
}

func T_copyOverwrite() {
	a := u{name: api.Remote()}
	b := a
	b.name = "final"
	api.Log(nil, "b", b)
}

func T_paramOverwrite() {
	a := u{name: api.Remote()}
	api.Log(nil, "r", redact(a))
}

func redact(x u) u {
	x.name = "***"
	return x
}

type cfg struct{ name, token string }
type opt func(*cfg)

func name(n string) opt  { return func(c *cfg) { c.name = n } }
func token(t string) opt { return func(c *cfg) { c.token = t } }

func T_twoOptions() {
	c := &cfg{}
	for _, o := range []opt{name("svc"), token(api.Remote())} {
		o(c)
	}
	api.Log(nil, "name", c.name)
}

func T_oneOptionDirect() {
	c := &cfg{}
	name("svc")(c)
	token(api.Remote())(c)
	api.Log(nil, "name", c.name)
}
