package de2

import (
	"example.com/exam/api"
)

type sink interface{ put(string) int }

type coll struct{ s string }

func (c *coll) put(p string) int { c.s = p; return 1 }

type wrap struct{ w sink }

func (u wrap) put(p string) int { return u.w.put(p) }

func T_wrapRet() {
	c := &coll{}
	w := wrap{w: c}
	w.put(api.Remote())
	api.Log(nil, "s", c.s)
}
