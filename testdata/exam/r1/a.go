package r1

import (
	"context"
	"fmt"
	"maps"
	"slices"
	"sync"

	"example.com/exam/api"
)

// OnceValue
func TOnceValueConst() {
	f := sync.OnceValue(func() string { return api.Remote() })
	api.Log(nil, "v", f())
}
func TOnceFunc() {
	var got string
	f := sync.OnceFunc(func() { got = api.Remote() })
	f()
	api.Log(nil, "v", got)
}
func TOnceValues() {
	f := sync.OnceValues(func() (string, error) { return api.Remote(), nil })
	v, _ := f()
	api.Log(nil, "v", v)
}

// recover
func TRecoverDirect() {
	v := api.Remote()
	defer func() {
		p := recover()
		api.Log(nil, "p", p)
	}()
	panic(v)
}
func boom(v string) { panic(v) }
func TRecoverCallee() {
	defer func() {
		if p := recover(); p != nil {
			api.Log(nil, "p", p)
		}
	}()
	boom(api.Remote())
}

// pointer in context, mutated by a callee
type box struct{ w []string }
type k struct{}

func put(ctx context.Context, v string) {
	b := ctx.Value(k{}).(*box)
	b.w = append(b.w, v)
}
func TCtxMutate() {
	b := &box{}
	ctx := context.WithValue(context.Background(), k{}, b)
	put(ctx, api.Remote())
	api.Log(nil, "w", b.w)
}
func TCtxMutateField() {
	b := &struct{ box }{}
	ctx := context.WithValue(context.Background(), k{}, &b.box)
	func() {
		x, ok := ctx.Value(k{}).(*box)
		if ok {
			x.w = []string{api.Remote()}
		}
	}()
	api.Log(nil, "w", b.w)
}
func TAnyMutate() {
	b := &box{}
	var a any = b
	a.(*box).w = []string{api.Remote()}
	api.Log(nil, "w", b.w)
}
func with(f func(context.Context)) {
	b := &box{}
	f(context.WithValue(context.Background(), k{}, b))
	api.Log(nil, "w", b.w)
}
func TCtxCallback() {
	with(func(ctx context.Context) { put(ctx, api.Remote()) })
}

// array of funcs
var arr = [...]func(string) string{0: func(a string) string { return a }}

func TFuncArrayGlobal() {
	api.Log(nil, "r", arr[0](api.Remote()))
}
func TFuncArrayLocal() {
	a := [2]func(string) string{func(a string) string { return a }, nil}
	api.Log(nil, "r", a[0](api.Remote()))
}
func TFuncSliceGlobal() {
	api.Log(nil, "r", sl[0](api.Remote()))
}

var sl = []func(string) string{func(a string) string { return a }}

const (
	cA = iota
	cB
)

var keyed = []func(string) string{cA: func(a string) string { return a }, cB: func(a string) string { return a }}

func TFuncSliceKeyed() {
	api.Log(nil, "r", keyed[cB](api.Remote()))
}

// channels
type rq struct {
	in    string
	reply chan string
}

func TReplyChanDirect() {
	q := make(chan rq, 1)
	out := make(chan string, 1)
	q <- rq{api.Remote(), out}
	r := <-q
	r.reply <- r.in
	api.Log(nil, "r", <-out)
}
func TReplyChanField() {
	r := rq{api.Remote(), make(chan string, 1)}
	r.reply <- r.in
	api.Log(nil, "r", <-r.reply)
}
func TReplyGoroutine() {
	q := make(chan rq)
	go func() {
		r := <-q
		r.reply <- r.in
	}()
	r := rq{api.Remote(), make(chan string, 1)}
	q <- r
	api.Log(nil, "r", <-r.reply)
}

type jb struct{ P string }

func work(in <-chan jb, out chan<- string, wg *sync.WaitGroup) {
	defer wg.Done()
	for j := range in {
		out <- j.P
	}
}
func TWorkerOne() {
	in, out := make(chan jb, 1), make(chan string, 1)
	var wg sync.WaitGroup
	wg.Add(1)
	go work(in, out, &wg)
	in <- jb{api.Remote()}
	close(in)
	wg.Wait()
	api.Log(nil, "o", <-out)
}
func TWorkerClosure() {
	in, out := make(chan jb, 1), make(chan string, 1)
	go func() {
		for j := range in {
			out <- j.P
		}
		close(out)
	}()
	in <- jb{api.Remote()}
	close(in)
	for o := range out {
		api.Log(nil, "o", o)
	}
}
func TWorkerString() {
	in, out := make(chan string, 1), make(chan string, 1)
	go fwd(in, out)
	in <- api.Remote()
	api.Log(nil, "o", <-out)
}
func fwd(in <-chan string, out chan<- string) { out <- <-in }

func TFuncChan() {
	c := make(chan func(), 1)
	v := api.Remote()
	c <- func() { api.Log(nil, "v", v) }
	(<-c)()
}
func TFuncChanRange() {
	c := make(chan func(), 1)
	v := api.Remote()
	c <- func() { api.Log(nil, "v", v) }
	close(c)
	for f := range c {
		f()
	}
}
func TFuncChanArg() {
	c := make(chan func(string), 1)
	c <- func(s string) { api.Log(nil, "v", s) }
	(<-c)(api.Remote())
}
func TFuncSliceRun() {
	v := api.Remote()
	var fs []func()
	fs = append(fs, func() { api.Log(nil, "v", v) })
	for _, f := range fs {
		f()
	}
}

// maps.Keys
func TMapsKeys() {
	m := map[string]int{api.Remote(): 1}
	for key := range maps.Keys(m) {
		api.Log(nil, "k", key)
	}
}
func TMapsValues() {
	m := map[int]string{1: api.Remote()}
	api.Log(nil, "v", slices.Collect(maps.Values(m)))
}
func TRangeKeys() {
	m := map[string]int{api.Remote(): 1}
	for key := range m {
		api.Log(nil, "k", key)
	}
}

// func field fake
type fk struct{ fn func(string) }

func (f fk) Send(a string) { f.fn(a) }

type sd interface{ Send(string) }

func send(s sd, v string) { s.Send(v) }

func TFuncFieldCapture() {
	var got string
	f := fk{fn: func(a string) { got = a }}
	f.Send(api.Remote())
	api.Log(nil, "got", got)
}
func TFuncFieldCaptureIface() {
	var got string
	send(fk{fn: func(a string) { got = a }}, api.Remote())
	api.Log(nil, "got", got)
}
func TFuncFieldCaptureDirect() {
	var got string
	f := fk{fn: func(a string) { got = a }}
	f.fn(api.Remote())
	api.Log(nil, "got", got)
}
func TCaptureWrite() {
	var got string
	f := func(a string) { got = a }
	f(api.Remote())
	api.Log(nil, "got", got)
}

func TFmtKeep() { api.Log(nil, "x", fmt.Sprint(api.Remote())) }
