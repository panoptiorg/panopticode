package wc1

import (
	"bytes"
	"example.com/exam/api"
)

type W2 struct{ w *bytes.Buffer }

func (u W2) put(p string) { u.w.WriteString(p) }

func T_valueRecvWriteString() {
	var buf bytes.Buffer
	W2{w: &buf}.put(api.Remote())
	api.Log(nil, "s", buf.String())
}
