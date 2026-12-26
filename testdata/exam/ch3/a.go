package ch3

import (
	"example.com/exam/api"
)

func send(out chan<- string, v string) { out <- v }

func T_sendDirectional() {
	ch := make(chan string, 1)
	send(ch, api.Remote())
	api.Log(nil, "v", <-ch)
}
