package ov3

import (
	"example.com/exam/api"
	"sync/atomic"
)

func T_captureReadOnlyThenReassign() {
	v := api.Remote()
	f := func() string { return v }
	v = "clean"
	api.Log(nil, "f", f())
}

func T_reassignBeforeCapture() {
	v := api.Remote()
	v = "clean"
	f := func() string { return v }
	api.Log(nil, "f", f())
}

func T_addrTakenReassign() {
	v := api.Remote()
	p := &v
	v = "clean"
	api.Log(nil, "p", *p)
}

func T_atomicStoreTwice() {
	var x atomic.Value
	x.Store(api.Remote())
	x.Store("clean")
	api.Log(nil, "x", x.Load())
}
