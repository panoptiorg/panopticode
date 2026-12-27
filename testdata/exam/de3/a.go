package de3

import (
	"example.com/exam/api"
)

type sink interface{ put(string) }

type coll struct{ s string }

func (c *coll) put(p string) { c.s = p }

type wrap struct{ w sink }

func (u *wrap) put(p string) { u.w.put("x" + p) }

func T_wrapIface() {
	c := &coll{}
	var w sink = &wrap{w: c}
	w.put(api.Remote())
	api.Log(nil, "s", c.s)
}

type holder struct{ c coll }

func (h *holder) add(p string) { h.c.put(p) }

func T_nestedValueField() {
	h := &holder{}
	h.add(api.Remote())
	api.Log(nil, "s", h.c.s)
}

type outer struct{ in *coll }

func (o outer) add(p string) { o.in.put(p) }

func T_valueRecvPtrField() {
	c := &coll{}
	o := outer{in: c}
	o.add(api.Remote())
	api.Log(nil, "s", c.s)
}

func T_localStructPtrField() {
	c := &coll{}
	o := outer{in: c}
	o.in.put(api.Remote())
	api.Log(nil, "s", c.s)
}
