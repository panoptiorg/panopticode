package wr6

import (
	"bytes"
	"example.com/exam/api"
	"io"
)

type svc struct{ out io.Writer }

func (s *svc) emit(v string) { s.out.Write([]byte(v)) }

func T_ifaceFieldBuffer() {
	b := &bytes.Buffer{}
	s := &svc{out: b}
	s.emit(api.Remote())
	api.Log(nil, "s", b.String())
}
