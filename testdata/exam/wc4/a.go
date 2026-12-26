package wc4

import (
	"bytes"
	"example.com/exam/api"
)

func T_localByteWrite() {
	var buf bytes.Buffer
	buf.Write([]byte(api.Remote()))
	api.Log(nil, "s", buf.String())
}

type W2 struct{ w *bytes.Buffer }

func T_fieldByteWrite() {
	b := &bytes.Buffer{}
	x := W2{w: b}
	x.w.Write([]byte(api.Remote()))
	api.Log(nil, "s", b.String())
}
