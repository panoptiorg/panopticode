package ar3

import (
	"example.com/exam/api"
)

func T_varAssignWholeOnly() {
	var a [1]string
	a[0] = api.Remote()
	api.Log(nil, "a", a)
}
