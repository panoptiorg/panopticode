package wc2

import (
	"bytes"
	"example.com/exam/api"
)

type W2 struct{ w *bytes.Buffer }

func (u *W2) put(p string) { u.w.WriteString(p) }

func T_ptrRecvLocalBuf() {
	var buf bytes.Buffer
	x := &W2{w: &buf}
	x.put(api.Remote())
	api.Log(nil, "s", buf.String())
}
