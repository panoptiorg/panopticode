package wc5

import (
	"example.com/exam/api"
	"strings"
)

type rep struct{ sb *strings.Builder }

func (r rep) line(s string) { r.sb.WriteString(s) }

func T_builderPtrField() {
	var sb strings.Builder
	r := rep{sb: &sb}
	r.line(api.Remote())
	api.Log(nil, "s", sb.String())
}

func T_builderPtrFieldRead() {
	r := rep{sb: &strings.Builder{}}
	r.line(api.Remote())
	api.Log(nil, "s", r.sb.String())
}
