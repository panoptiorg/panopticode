package wr2

import (
	"bytes"
	"example.com/exam/api"
	"io"
)

func write(w io.Writer, s string) { w.Write([]byte(s)) }

func T_writerParam() {
	var buf bytes.Buffer
	write(&buf, api.Remote())
	api.Log(nil, "s", buf.String())
}

func writeS(w io.Writer, s string) { io.WriteString(w, s) }

func T_writerParamWS() {
	var buf bytes.Buffer
	writeS(&buf, api.Remote())
	api.Log(nil, "s", buf.String())
}
