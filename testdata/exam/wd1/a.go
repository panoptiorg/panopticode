package wd1

import (
	"example.com/exam/api"
	"strings"
)

type rep struct{ sb *strings.Builder }

func line(r rep, s string) { r.sb.WriteString(s) }

func T_valueParam() {
	r := rep{sb: &strings.Builder{}}
	line(r, api.Remote())
	api.Log(nil, "s", r.sb.String())
}
