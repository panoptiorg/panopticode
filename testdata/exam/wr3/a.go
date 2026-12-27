package wr3

import (
	"bufio"
	"bytes"
	"example.com/exam/api"
	"fmt"
	"strings"
)

func writeB(w *bytes.Buffer, s string) { w.WriteString(s) }

func T_bufParam() {
	var buf bytes.Buffer
	writeB(&buf, api.Remote())
	api.Log(nil, "s", buf.String())
}

type rep struct{ sb strings.Builder }

func (r *rep) line(s string) { r.sb.WriteString(s) }

func T_builderMethod() {
	r := &rep{}
	r.line(api.Remote())
	api.Log(nil, "s", r.sb.String())
}

func T_bufio() {
	var buf bytes.Buffer
	w := bufio.NewWriter(&buf)
	w.WriteString(api.Remote())
	w.Flush()
	api.Log(nil, "s", buf.String())
}

func T_bufioFprint() {
	var buf bytes.Buffer
	w := bufio.NewWriter(&buf)
	fmt.Fprint(w, api.Remote())
	w.Flush()
	api.Log(nil, "s", buf.String())
}
