package r5

import (
	"strings"

	"example.com/exam/api"
)

// closure kept in a field, called directly, writing captured state
type repo struct{ save func(string) }
type spy struct{ calls []string }

func TSpyAppend() {
	s := &spy{}
	r := repo{save: func(v string) { s.calls = append(s.calls, v) }}
	r.save(api.Remote())
	api.Log(nil, "calls", s.calls)
}
func TFieldFuncWritesMap() {
	m := map[string]string{}
	r := repo{save: func(v string) { m["k"] = v }}
	r.save(api.Remote())
	api.Log(nil, "m", m)
}
func (r repo) Do(v string) { r.save(v) }
func TViaMethodAppend() {
	var got []string
	r := repo{save: func(v string) { got = append(got, v) }}
	r.Do(api.Remote())
	api.Log(nil, "got", got)
}
func newRepo(dst *[]string) repo {
	return repo{save: func(v string) { *dst = append(*dst, v) }}
}
func TCtorClosure() {
	var got []string
	newRepo(&got).save(api.Remote())
	api.Log(nil, "got", got)
}
func TFuncReturnsValue() {
	v := api.Remote()
	r := struct{ load func() string }{func() string { return v }}
	api.Log(nil, "v", r.load())
}

// task pool
type pool struct {
	tasks chan func()
	done  chan struct{}
}

func newPool() *pool {
	p := &pool{tasks: make(chan func(), 8), done: make(chan struct{})}
	go func() {
		for t := range p.tasks {
			t()
		}
		close(p.done)
	}()
	return p
}
func TPool() {
	p := newPool()
	v := api.Remote()
	p.tasks <- func() { api.Log(nil, "task", v) }
	close(p.tasks)
	<-p.done
}

type q struct {
	tasks chan string
	done  chan bool
}

func start() *q {
	p := &q{make(chan string, 1), make(chan bool)}
	go func() {
		for t := range p.tasks {
			api.Log(nil, "t", t)
		}
		close(p.done)
	}()
	return p
}
func TPoolStrings() {
	p := start()
	p.tasks <- api.Remote()
	close(p.tasks)
	<-p.done
}

// recover forms
func safe(f func()) (err any) {
	defer func() { err = recover() }()
	f()
	return
}
func TRecoverNamed() {
	v := api.Remote()
	api.Log(nil, "e", safe(func() { panic(v) }))
}

type perr struct{ v string }

func TPanicStruct() {
	defer func() {
		r := recover()
		if e, ok := r.(perr); ok {
			api.Log(nil, "e", e.v)
		}
	}()
	panic(perr{api.Remote()})
}

func TStringsFields() {
	for _, f := range strings.Fields("a " + strings.TrimSpace(api.Remote())[:1]) {
		_ = f
	}
	api.Log(nil, "n", "done")
}
