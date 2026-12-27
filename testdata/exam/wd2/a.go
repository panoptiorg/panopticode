package wd2

import (
	"example.com/exam/api"
)

type coll struct{ s string }

func (c *coll) put(s string) { c.s = s }

type rep struct{ c *coll }

func line(r rep, s string) { r.c.s = s }

func T_valueParamOwnDirect() {
	r := rep{c: &coll{}}
	line(r, api.Remote())
	api.Log(nil, "s", r.c.s)
}

type rm struct{ m map[string]string }

func (r rm) set(s string) { r.m["k"] = s }

func T_valueRecvMap() {
	r := rm{m: map[string]string{}}
	r.set(api.Remote())
	api.Log(nil, "s", r.m["k"])
}

type rs struct{ s []string }

func (r rs) set(v string) { r.s[0] = v }

func T_valueRecvSlice() {
	r := rs{s: make([]string, 1)}
	r.set(api.Remote())
	api.Log(nil, "s", r.s[0])
}

type rc struct{ ch chan string }

func (r rc) set(v string) { r.ch <- v }

func T_valueRecvChan() {
	r := rc{ch: make(chan string, 1)}
	r.set(api.Remote())
	api.Log(nil, "s", <-r.ch)
}

type rp struct{ p *string }

func (r rp) set(v string) { *r.p = v }

func T_valueRecvStrPtr() {
	var s string
	r := rp{p: &s}
	r.set(api.Remote())
	api.Log(nil, "s", s)
}
