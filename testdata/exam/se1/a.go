package se1

import (
	"example.com/exam/api"
)

func T_selectSendDefault() {
	c := make(chan string, 1)
	select {
	case c <- api.Remote():
	default:
	}
	api.Log(nil, "v", <-c)
}
