package mc1

import (
	"example.com/exam/api"
)

type job struct{ out *string }

func T_ptrThroughChan() {
	c := make(chan job, 1)
	var s string
	c <- job{out: &s}
	j := <-c
	*j.out = api.Remote()
	api.Log(nil, "s", s)
}

func T_ptrThroughSlice() {
	var s string
	js := []job{{out: &s}}
	*js[0].out = api.Remote()
	api.Log(nil, "s", s)
}

func T_ptrThroughMap() {
	var s string
	m := map[string]job{"a": {out: &s}}
	j := m["a"]
	*j.out = api.Remote()
	api.Log(nil, "s", s)
}

type box struct{ v string }

func T_objThroughChan() {
	c := make(chan *box, 1)
	b := &box{}
	c <- b
	j := <-c
	j.v = api.Remote()
	api.Log(nil, "s", b.v)
}

type w struct{ b *box }

func T_objInStructThroughChan() {
	c := make(chan w, 1)
	b := &box{}
	c <- w{b: b}
	j := <-c
	j.b.v = api.Remote()
	api.Log(nil, "s", b.v)
}

func T_objInStructInSlice() {
	b := &box{}
	js := []w{{b: b}}
	for _, j := range js {
		j.b.v = api.Remote()
	}
	api.Log(nil, "s", b.v)
}
