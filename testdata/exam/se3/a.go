package se3

import (
	"example.com/exam/api"
)

type req struct {
	q     string
	reply chan string
}

func serve(in chan req) {
	r := <-in
	r.reply <- r.q
}

func T_replyServe() {
	in := make(chan req, 1)
	rc := make(chan string, 1)
	in <- req{q: api.Remote(), reply: rc}
	serve(in)
	api.Log(nil, "reply", <-rc)
}
