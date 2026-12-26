package wc3

import (
	"bytes"
	"example.com/exam/api"
)

func put(w *bytes.Buffer, p string) { w.Write([]byte(p)) }

func T_paramByteWrite() {
	var buf bytes.Buffer
	put(&buf, api.Remote())
	api.Log(nil, "s", buf.String())
}
