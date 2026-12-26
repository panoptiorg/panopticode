package de1

import (
	"example.com/exam/api"
)

type sink interface{ put(string) }

type coll struct{ s string }

func (c *coll) put(p string) { c.s = p }

type wrap struct{ w sink }

func (u wrap) put(p string) { u.w.put(p) }

func T_wrapNoRet() {
	c := &coll{}
	w := wrap{w: c}
	w.put(api.Remote())
	api.Log(nil, "s", c.s)
}
