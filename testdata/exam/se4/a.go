package se4

import (
	"example.com/exam/api"
)

func T_replyInline() {
	cc := make(chan chan string, 1)
	rc := make(chan string, 1)
	cc <- rc
	out := <-cc
	out <- api.Remote()
	api.Log(nil, "reply", <-rc)
}

func use(cc chan chan string) { (<-cc) <- api.Remote() }

func T_replyFunc() {
	cc := make(chan chan string, 1)
	rc := make(chan string, 1)
	cc <- rc
	use(cc)
	api.Log(nil, "reply", <-rc)
}

type job struct{ out *string }

func T_ptrThroughChan() {
	c := make(chan job, 1)
	var s string
	c <- job{out: &s}
	j := <-c
	*j.out = api.Remote()
	api.Log(nil, "s", s)
}
