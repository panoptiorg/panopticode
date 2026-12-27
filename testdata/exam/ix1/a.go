package ix1

import (
	"example.com/exam/api"
)

func T_indexOther() {
	a := []string{api.Remote(), "x"}
	api.Log(nil, "1", a[1])
}

func T_appendIndexOther() {
	var a []string
	a = append(a, "x")
	a = append(a, api.Remote())
	api.Log(nil, "0", a[0])
}

func T_mapOtherKey() {
	m := map[string]string{"a": api.Remote(), "b": "x"}
	api.Log(nil, "b", m["b"])
}

func T_mapOtherKeyWrite() {
	m := map[string]string{}
	m["a"] = api.Remote()
	m["b"] = "x"
	api.Log(nil, "b", m["b"])
}

func T_tail() {
	a := []string{api.Remote(), "b"}
	api.Log(nil, "tail", a[1:])
}

func T_reslice() {
	a := []string{api.Remote()}
	a = a[:0]
	api.Log(nil, "a", a)
}
