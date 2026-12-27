package clos

import (
	"fmt"

	"example.com/exam/api"
)

func T_captureChange() {
	v := "clean"
	f := func() { v = api.Remote() }
	api.Log(nil, "before", v)
	f()
	api.Log(nil, "after", v)
}

func T_captureOverwrite() {
	v := api.Remote()
	f := func() { v = "clean" }
	f()
	api.Log(nil, "after", v)
}

func T_counterClosure() {
	var items []string
	add := func(s string) { items = append(items, s) }
	add(api.Remote())
	add("x")
	api.Log(nil, "items", items)
}

func mkGetter(s string) func() string { return func() string { return s } }

func T_returnedClosure() {
	a := mkGetter(api.Remote())
	b := mkGetter("clean")
	api.Log(nil, "a", a())
	api.Log(nil, "b", b())
}

func T_deferNamed() {
	r := deferNamed()
	api.Log(nil, "r", r)
}

func deferNamed() (out string) {
	defer func() { out = api.Remote() }()
	return "clean"
}

func T_deferOverrides() {
	r := deferOverrides()
	api.Log(nil, "r", r)
}

func deferOverrides() (out string) {
	defer func() { out = "clean" }()
	return api.Remote()
}

func T_deferReadsResult() {
	deferReads()
}

func deferReads() (out string) {
	defer func() { api.Log(nil, "final", out) }()
	out = api.Remote()
	return
}

func T_deferArgEval() {
	v := api.Remote()
	defer api.Log(nil, "evaluated", v)
	v = "clean"
	api.Log(nil, "now", v)
}

func T_deferArgEvalClean() {
	v := "clean"
	defer api.Log(nil, "evaluated", v)
	v = api.Remote()
	api.Log(nil, "now", v)
}

func T_deferClosureLate() {
	v := "clean"
	defer func() { api.Log(nil, "late", v) }()
	v = api.Remote()
}

func T_deferOrder() {
	v := "clean"
	func() {
		defer func() { api.Log(nil, "second", v) }()
		defer func() { v = api.Remote() }()
		api.Log(nil, "body", v)
	}()
}

func recoverString() (msg string) {
	defer func() {
		if r := recover(); r != nil {
			msg = fmt.Sprintf("recovered: %v", r)
		}
	}()
	panic(api.Remote())
}

func T_recoverNamed() {
	api.Log(nil, "m", recoverString())
}

type boom struct{ id string }

func thrower(id string) { panic(&boom{id: id}) }

func T_recoverTyped() {
	defer func() {
		if r := recover(); r != nil {
			if b, ok := r.(*boom); ok {
				api.Log(nil, "boom", b.id)
			}
		}
	}()
	thrower(api.Remote())
}

func safeDiv() (err error) {
	defer func() {
		if r := recover(); r != nil {
			err = fmt.Errorf("caught %v", r)
		}
	}()
	var m map[string]string
	m["a"] = api.Remote()
	return nil
}

func T_recoverRuntime() {
	err := safeDiv()
	api.Log(nil, "err", err.Error())
}

func apply(f func(string) string, s string) string { return f(s) }

func T_funcParam() {
	id := func(s string) string { return s }
	drop := func(string) string { return "clean" }
	a := apply(id, api.Remote())
	b := apply(drop, api.Remote())
	api.Log(nil, "a", a)
	api.Log(nil, "b", b)
}

func T_loopClosures() {
	var fs []func() string
	for _, s := range []string{api.Remote(), "z"} {
		fs = append(fs, func() string { return s })
	}
	api.Log(nil, "first", fs[0]())
}

func T_funcMap() {
	handlers := map[string]func(string) string{
		"keep": func(s string) string { return s },
		"drop": func(s string) string { return "" },
	}
	api.Log(nil, "keep", handlers["keep"](api.Remote()))
	api.Log(nil, "drop", handlers["drop"](api.Remote()))
}

func T_recursiveClosure() {
	var walk func(n int, acc string) string
	walk = func(n int, acc string) string {
		if n == 0 {
			return acc
		}
		return walk(n-1, acc+"/x")
	}
	api.Log(nil, "walk", walk(3, api.Remote()))
}

func T_iife() {
	a, b := func() (string, string) { return "ok", api.Remote() }()
	api.Log(nil, "a", a)
	api.Log(nil, "b", b)
}

type option func(*config)
type config struct{ name, token, region string }

func withName(n string) option  { return func(c *config) { c.name = n } }
func withToken(t string) option { return func(c *config) { c.token = t } }

func newConfig(opts ...option) *config {
	c := &config{region: "eu"}
	for _, o := range opts {
		o(c)
	}
	return c
}

func T_funcOptions() {
	c := newConfig(withName("svc"), withToken(api.Remote()))
	api.Log(nil, "name", c.name)
	api.Log(nil, "token", c.token)
	api.Log(nil, "region", c.region)
}

type middleware func(next func(string)) func(string)

func T_middleware() {
	tag := func(next func(string)) func(string) {
		return func(s string) { next("req=" + s) }
	}
	var h func(string) = func(s string) { api.Log(nil, "handled", s) }
	for _, m := range []middleware{tag} {
		h = m(h)
	}
	h(api.Remote())
}
