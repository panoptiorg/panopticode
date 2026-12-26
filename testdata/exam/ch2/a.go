package ch2

import (
	"example.com/exam/api"
)

func T_sendClosureParam() {
	ch := make(chan string, 1)
	send := func(v string) { ch <- v }
	send(api.Remote())
	api.Log(nil, "v", <-ch)
}

func recv(in chan string) { api.Log(nil, "r", <-in) }

func T_recvParam() {
	ch := make(chan string, 1)
	ch <- api.Remote()
	recv(ch)
}

type box struct{ ch chan string }

func (b *box) put(v string) { b.ch <- v }

func T_sendMethod() {
	b := &box{ch: make(chan string, 1)}
	b.put(api.Remote())
	api.Log(nil, "v", <-b.ch)
}

func put(m map[string]string, v string) { m["k"] = v }

func T_mapParam() {
	m := map[string]string{}
	put(m, api.Remote())
	api.Log(nil, "m", m["k"])
}

func setP(p *string, v string) { *p = v }

func T_ptrParam() {
	var s string
	setP(&s, api.Remote())
	api.Log(nil, "s", s)
}

func setS(s []string, v string) { s[0] = v }

func T_sliceParam() {
	s := make([]string, 1)
	setS(s, api.Remote())
	api.Log(nil, "s", s)
}
