package ge1

import (
	"example.com/exam/api"
)

func T_funcSlice() {
	fs := []func(string) (string, string){
		func(s string) (string, string) { return s, "" },
	}
	a, b := fs[0](api.Remote())
	api.Log(nil, "a", a)
	api.Log(nil, "b", b)
}
