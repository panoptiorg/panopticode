package ar4

import (
	"example.com/exam/api"
	"fmt"
	"strings"
)

func T_arrSliceJoin() {
	a := [2]string{api.Remote()}
	api.Log(nil, "j", strings.Join(a[:], ","))
}

func ret() [2]string {
	var a [2]string
	a[1] = api.Remote()
	return a
}

func T_arrReturnIndex() {
	a := ret()
	api.Log(nil, "a", a[1])
}

func T_arrSprint() {
	var a [2]string
	a[1] = api.Remote()
	api.Log(nil, "a", fmt.Sprint(a))
}

func T_arrPassIndex() {
	var a [2]string
	a[1] = api.Remote()
	use(a)
}

func use(a [2]string) { api.Log(nil, "u", a[1]) }
