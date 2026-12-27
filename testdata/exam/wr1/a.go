package wr1

import (
	"bytes"
	"example.com/exam/api"
	"io"
)

type wrapW struct{ w io.Writer }

func (u wrapW) Write(p []byte) (int, error) { return u.w.Write(p) }

func T_ownWriterDirect() {
	var buf bytes.Buffer
	w := wrapW{w: &buf}
	w.Write([]byte(api.Remote()))
	api.Log(nil, "s", buf.String())
}
