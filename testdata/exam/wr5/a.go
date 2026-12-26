package wr5

import (
	"example.com/exam/api"
	"io"
)

type coll struct{ s string }

func (c *coll) Write(p []byte) (int, error) { c.s += string(p); return len(p), nil }

func write(w io.Writer, s string) { w.Write([]byte(s)) }

func T_ifaceParamOwn() {
	c := &coll{}
	write(c, api.Remote())
	api.Log(nil, "s", c.s)
}

type svc struct{ out io.Writer }

func (s *svc) emit(v string) { s.out.Write([]byte(v)) }

func T_ifaceFieldOwn() {
	c := &coll{}
	s := &svc{out: c}
	s.emit(api.Remote())
	api.Log(nil, "s", c.s)
}
