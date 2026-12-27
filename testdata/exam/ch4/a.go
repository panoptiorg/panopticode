package ch4

import (
	"example.com/exam/api"
)

func recv(in <-chan string) string { return <-in }

func T_recvDirectional() {
	ch := make(chan string, 1)
	ch <- api.Remote()
	api.Log(nil, "v", recv(ch))
}

func T_localDirectional() {
	ch := make(chan string, 1)
	var out chan<- string = ch
	out <- api.Remote()
	api.Log(nil, "v", <-ch)
}

type src struct{ c chan string }

func (s *src) Out() <-chan string { return s.c }

func T_returnDirectional() {
	s := &src{c: make(chan string, 1)}
	s.c <- api.Remote()
	api.Log(nil, "v", <-s.Out())
}
