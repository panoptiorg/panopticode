package wb1

import (
	"bytes"
	"example.com/exam/api"
)

type h struct{ w *bytes.Buffer }

func T_fieldAliasLocalVar() {
	var buf bytes.Buffer
	x := h{w: &buf}
	x.w.WriteString(api.Remote())
	api.Log(nil, "s", buf.String())
}

func T_fieldAliasAmpLit() {
	buf := &bytes.Buffer{}
	x := h{w: buf}
	x.w.WriteString(api.Remote())
	api.Log(nil, "s", buf.String())
}

func T_fieldAliasNew() {
	buf := new(bytes.Buffer)
	x := h{w: buf}
	x.w.WriteString(api.Remote())
	api.Log(nil, "s", buf.String())
}

func T_localPtr() {
	var buf bytes.Buffer
	p := &buf
	p.WriteString(api.Remote())
	api.Log(nil, "s", buf.String())
}
