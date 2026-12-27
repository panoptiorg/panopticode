package r3

import (
	"context"
	"sync"

	"example.com/exam/api"
)

func fwd(in <-chan string, out chan<- string) { out <- <-in }
func fwdBi(in chan string, out chan string)   { out <- <-in }
func emit(v string, out chan<- string)        { out <- v }
func emitBi(v string, out chan string)        { out <- v }

func TGoNamedDirectional() {
	out := make(chan string, 1)
	go emit(api.Remote(), out)
	api.Log(nil, "o", <-out)
}
func TCallDirectional() {
	out := make(chan string, 1)
	emit(api.Remote(), out)
	api.Log(nil, "o", <-out)
}
func TGoNamedBi() {
	out := make(chan string, 1)
	go emitBi(api.Remote(), out)
	api.Log(nil, "o", <-out)
}
func TCallFwd() {
	in, out := make(chan string, 1), make(chan string, 1)
	in <- api.Remote()
	fwdBi(in, out)
	api.Log(nil, "o", <-out)
}
func TGoFwdSendFirst() {
	in, out := make(chan string, 1), make(chan string, 1)
	in <- api.Remote()
	go fwdBi(in, out)
	api.Log(nil, "o", <-out)
}
func TGoFwdSendAfter() {
	in, out := make(chan string, 1), make(chan string, 1)
	go fwdBi(in, out)
	in <- api.Remote()
	api.Log(nil, "o", <-out)
}
func TClosureFwdSendAfter() {
	in, out := make(chan string, 1), make(chan string, 1)
	go func() { out <- <-in }()
	in <- api.Remote()
	api.Log(nil, "o", <-out)
}
func TGoLitArgsSendAfter() {
	in, out := make(chan string, 1), make(chan string, 1)
	go func(a, b chan string) { b <- <-a }(in, out)
	in <- api.Remote()
	api.Log(nil, "o", <-out)
}

type w struct{ in, out chan string }

func (x *w) loop() {
	for s := range x.in {
		x.out <- s
	}
}
func TGoMethodLoop() {
	x := &w{make(chan string, 1), make(chan string, 1)}
	go x.loop()
	x.in <- api.Remote()
	api.Log(nil, "o", <-x.out)
}

type fp struct{ t chan func() }

func TFieldFuncChan() {
	p := fp{make(chan func(), 1)}
	done := make(chan bool)
	go func() {
		for f := range p.t {
			f()
		}
		done <- true
	}()
	v := api.Remote()
	p.t <- func() { api.Log(nil, "v", v) }
	close(p.t)
	<-done
}

type rq struct{ ch chan string }

func TChanInStructInChan() {
	q := make(chan rq, 1)
	out := make(chan string, 1)
	q <- rq{out}
	r := <-q
	r.ch <- api.Remote()
	api.Log(nil, "r", <-out)
}
func TChanInChan() {
	q := make(chan chan string, 1)
	out := make(chan string, 1)
	q <- out
	c := <-q
	c <- api.Remote()
	api.Log(nil, "r", <-out)
}
func TChanInStruct() {
	out := make(chan string, 1)
	r := rq{out}
	r.ch <- api.Remote()
	api.Log(nil, "r", <-out)
}
func TChanInSlice() {
	out := make(chan string, 1)
	l := []chan string{out}
	for _, c := range l {
		c <- api.Remote()
	}
	api.Log(nil, "r", <-out)
}

// func in struct field
type h struct{ fn func(string) }

func TFieldFuncWritesCapture() {
	var got string
	x := h{func(a string) { got = a }}
	x.fn(api.Remote())
	api.Log(nil, "got", got)
}
func TFieldFuncWritesCapturePtr() {
	var got string
	x := &h{fn: func(a string) { got = a }}
	x.fn(api.Remote())
	api.Log(nil, "got", got)
}
func TFieldFuncReadsCapture() {
	v := api.Remote()
	x := h{func(a string) { api.Log(nil, "v", a+v) }}
	x.fn("k")
}
func TFieldFuncArgToSink() {
	x := h{func(a string) { api.Log(nil, "v", a) }}
	x.fn(api.Remote())
}
func TFieldFuncWritesPtr() {
	got := new(string)
	x := h{func(a string) { *got = a }}
	x.fn(api.Remote())
	api.Log(nil, "got", *got)
}
func TSliceFuncWritesCapture() {
	var got string
	x := []func(string){func(a string) { got = a }}
	x[0](api.Remote())
	api.Log(nil, "got", got)
}
func TMapFuncWritesCapture() {
	var got string
	x := map[string]func(string){"a": func(a string) { got = a }}
	x["a"](api.Remote())
	api.Log(nil, "got", got)
}
func TParamFuncWritesCapture() {
	var got string
	call(func(a string) { got = a })
	api.Log(nil, "got", got)
}
func call(f func(string)) { f(api.Remote()) }

// arrays
func id(a string) string { return a }
func TArrayFuncNamed() {
	a := [1]func(string) string{id}
	api.Log(nil, "r", a[0](api.Remote()))
}
func TArrayString() {
	a := [2]string{api.Remote(), "x"}
	api.Log(nil, "r", a[0])
}
func TArrayIface() {
	a := [1]doer{d{}}
	api.Log(nil, "r", a[0].do(api.Remote()))
}

type doer interface{ do(string) string }
type d struct{}

func (d) do(s string) string { return s }

var garr = [1]func(string) string{id}

func TArrayFuncGlobalRange() {
	for _, f := range garr {
		api.Log(nil, "r", f(api.Remote()))
	}
}

// once
func TOnceDoReturn() {
	var o sync.Once
	var v string
	o.Do(func() { v = api.Remote() })
	api.Log(nil, "v", v)
}

// ctx alias
type k struct{}
type box struct{ w string }

func TCtxReadBack() {
	b := &box{}
	ctx := context.WithValue(context.Background(), k{}, b)
	b.w = api.Remote()
	api.Log(nil, "v", ctx.Value(k{}).(*box).w)
}
func TCtxWriteThrough() {
	b := &box{}
	ctx := context.WithValue(context.Background(), k{}, b)
	ctx.Value(k{}).(*box).w = api.Remote()
	api.Log(nil, "v", b.w)
}
func TCtxWriteReadCtx() {
	ctx := context.WithValue(context.Background(), k{}, &box{})
	ctx.Value(k{}).(*box).w = api.Remote()
	api.Log(nil, "v", ctx.Value(k{}).(*box).w)
}
