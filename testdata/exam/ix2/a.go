package ix2

import (
	"example.com/exam/api"
	"strconv"
	"strings"
)

func T_atoi() {
	n, _ := strconv.Atoi(api.Remote())
	api.Log(nil, "n", n)
}

func T_parseBool() {
	b, _ := strconv.ParseBool(api.Remote())
	api.Log(nil, "b", b)
}

func T_builderReset() {
	var a strings.Builder
	a.WriteString(api.Remote())
	a.Reset()
	api.Log(nil, "a", a.String())
}

type s struct{ v string }

func T_zeroAssign() {
	a := s{v: api.Remote()}
	a = s{}
	api.Log(nil, "a", a)
}

func T_assertWrong() {
	var v any = api.Remote()
	n, _ := v.(int)
	api.Log(nil, "n", n)
}
