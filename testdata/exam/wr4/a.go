package wr4

import (
	"example.com/exam/api"
	"io"
)

type coll struct{ s string }

func (c *coll) Write(p []byte) (int, error) { c.s += string(p); return len(p), nil }

type wrap struct{ w io.Writer }

func (u wrap) Write(p []byte) (int, error) { return u.w.Write(p) }

func T_wrapOwn() {
	c := &coll{}
	w := wrap{w: c}
	w.Write([]byte(api.Remote()))
	api.Log(nil, "s", c.s)
}

func T_directOwn() {
	c := &coll{}
	c.Write([]byte(api.Remote()))
	api.Log(nil, "s", c.s)
}
