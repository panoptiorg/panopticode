package wr9

import (
	"example.com/exam/api"
	"io"
)

type coll struct{ s string }

func (c *coll) Write(p []byte) (int, error) { c.s = string(p); return len(p), nil }

type wrap struct{ w io.Writer }

func (u wrap) emit(p []byte) { u.w.Write(p) }

func T_wrapValueRecv() {
	c := &coll{}
	w := wrap{w: c}
	w.emit([]byte(api.Remote()))
	api.Log(nil, "s", c.s)
}
