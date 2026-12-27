package ov1

import (
	"example.com/exam/api"
)

func T_closureOverwrite() {
	v := api.Remote()
	f := func() { v = "clean" }
	f()
	api.Log(nil, "after", v)
}

func T_ptrOverwrite() {
	v := api.Remote()
	clear1(&v)
	api.Log(nil, "after", v)
}

func clear1(p *string) { *p = "clean" }

type u struct{ name string }

func T_fieldOverwritePlain() {
	x := u{name: api.Remote()}
	x.name = "clean"
	api.Log(nil, "now", x.name)
}

func T_fieldOverwriteHeap() {
	x := &u{name: api.Remote()}
	x.name = "clean"
	api.Log(nil, "now", x.name)
}

func (x *u) redact() { x.name = "***" }

func T_methodRedact() {
	x := &u{name: api.Remote()}
	x.redact()
	api.Log(nil, "now", x.name)
}

func T_methodRedactWhole() {
	x := u{name: api.Remote()}
	x.redact()
	api.Log(nil, "now", x)
}

func (x u) get() string { return x.name }

func T_fieldOverwriteAfterBound() {
	x := u{name: api.Remote()}
	f := x.get
	x.name = "clean"
	api.Log(nil, "now", x.name)
	_ = f
}

func T_deferOverrides() {
	api.Log(nil, "r", over())
}

func over() (out string) {
	defer func() { out = "clean" }()
	return api.Remote()
}

func T_bodyBeforeDeferredAssign() {
	v := "clean"
	func() {
		defer func() { v = api.Remote() }()
		api.Log(nil, "body", v)
	}()
}

func T_beforeClosureCall() {
	v := "clean"
	f := func() { v = api.Remote() }
	api.Log(nil, "before", v)
	f()
}

func T_beforePtrCall() {
	v := "clean"
	api.Log(nil, "before", v)
	set(&v, api.Remote())
}

func set(p *string, s string) { *p = s }
