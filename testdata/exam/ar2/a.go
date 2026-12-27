package ar2

import (
	"example.com/exam/api"
)

func T_litIndex() {
	a := [2]string{api.Remote()}
	api.Log(nil, "s", a[0])
}

func T_varAssignIndex() {
	var a [2]string
	a[0] = api.Remote()
	api.Log(nil, "s", a[0])
}

func T_varAssignWhole() {
	var a [2]string
	a[0] = api.Remote()
	api.Log(nil, "a", a)
}
