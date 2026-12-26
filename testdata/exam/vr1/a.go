package vr1

import (
	"example.com/exam/api"
	"strings"
)

type rep struct{ sb *strings.Builder }

type own struct{ s string }
type rep2 struct{ o *own }

func (r rep2) set(s string) { r.o.s = s }

func T_valueRecvOwn() {
	r := rep2{o: &own{}}
	r.set(api.Remote())
	api.Log(nil, "s", r.o.s)
}

func (r rep) line(s string) { r.sb.WriteString(s) }

func T_valueRecvLib() {
	r := rep{sb: &strings.Builder{}}
	r.line(api.Remote())
	api.Log(nil, "s", r.sb.String())
}

type rep3 struct{ sb strings.Builder }

func fill(r *rep3, s string) { r.sb.WriteString(s) }

func T_ptrParamLib() {
	r := &rep3{}
	fill(r, api.Remote())
	api.Log(nil, "s", r.sb.String())
}

func fillB(sb *strings.Builder, s string) { sb.WriteString(s) }

func T_libPtrParam() {
	sb := &strings.Builder{}
	fillB(sb, api.Remote())
	api.Log(nil, "s", sb.String())
}
