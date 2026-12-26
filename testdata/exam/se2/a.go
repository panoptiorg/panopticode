package se2

import (
	"example.com/exam/api"
)

func T_selectSendAndRecv() {
	c := make(chan string, 1)
	done := make(chan struct{})
	select {
	case c <- api.Remote():
	case <-done:
	}
	api.Log(nil, "v", <-c)
}
