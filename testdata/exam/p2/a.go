package p2

import (
	"context"
	"sort"
	"strings"
	"sync"

	"example.com/exam/api"
)

type keyA struct{}
type keyB struct{}

func TContextKeys() {
	ctx := context.WithValue(context.Background(), keyA{}, api.Remote())
	ctx = context.WithValue(ctx, keyB{}, api.Remote())
	a, _ := ctx.Value(keyA{}).(string)
	b, _ := ctx.Value(keyB{}).(string)
	api.Log(nil, "a", a)
	api.Log(nil, "b", b)
}

type ctxKey string

func TContextStringKeys() {
	base := context.Background()
	c1 := context.WithValue(base, ctxKey("user"), api.Remote())
	c2 := context.WithValue(base, ctxKey("trace"), api.Remote())
	a, _ := c1.Value(ctxKey("user")).(string)
	b, _ := c2.Value(ctxKey("user")).(string)
	api.Log(nil, "a", a)
	api.Log(nil, "b", b)
}

func TChannels() {
	a := make(chan string, 1)
	b := make(chan string, 1)
	a <- api.Remote()
	b <- api.Remote()
	api.Log(nil, "a", <-a)
	api.Log(nil, "b", <-b)
}

func worker(in <-chan string, out chan<- string, wg *sync.WaitGroup) {
	defer wg.Done()
	for v := range in {
		out <- v
	}
}

func TTwoPipelines() {
	var wg sync.WaitGroup
	in1, out1 := make(chan string, 1), make(chan string, 1)
	in2, out2 := make(chan string, 1), make(chan string, 1)
	wg.Add(2)
	go worker(in1, out1, &wg)
	go worker(in2, out2, &wg)
	in1 <- api.Remote()
	in2 <- api.Remote()
	close(in1)
	close(in2)
	wg.Wait()
	api.Log(nil, "1", <-out1)
	api.Log(nil, "2", <-out2)
}

type Box[T any] struct{ v T }

func (b *Box[T]) Set(v T) { b.v = v }
func (b *Box[T]) Get() T  { return b.v }

func TGenericBoxes() {
	a := &Box[string]{}
	b := &Box[string]{}
	a.Set(api.Remote())
	b.Set(api.Remote())
	api.Log(nil, "a", a.Get())
	api.Log(nil, "b", b.Get())
}

type Stack[T any] struct{ items []T }

func (s *Stack[T]) Push(v T) { s.items = append(s.items, v) }
func (s *Stack[T]) Pop() T {
	v := s.items[len(s.items)-1]
	s.items = s.items[:len(s.items)-1]
	return v
}

func TGenericStacks() {
	var a, b Stack[string]
	a.Push(api.Remote())
	b.Push(api.Remote())
	api.Log(nil, "a", a.Pop())
	api.Log(nil, "b", b.Pop())
}

func first[T any](a, b T) T  { return a }
func second[T any](a, b T) T { return b }

func TGenericPick() {
	api.Log(nil, "first", first(api.Remote(), api.Remote()))
	api.Log(nil, "second", second(api.Remote(), api.Remote()))
}

func nth(n int, a, b string) string {
	if n == 0 {
		return a
	}
	return nth(n-1, b, a)
}

func TRecursionSwap() {
	v := nth(2, api.Remote(), api.Remote())
	api.Log(nil, "v", v)
}

func drop(n int, s string) string {
	if n == 0 {
		return s
	}
	return drop(n-1, "cleared")
}

func TRecursionDrop() {
	a := drop(0, api.Remote())
	b := drop(3, api.Remote())
	api.Log(nil, "a", a)
	api.Log(nil, "b", b)
}

func TLoopClosures() {
	vals := []string{api.Remote(), "b"}
	var fs []func() string
	for _, v := range vals {
		fs = append(fs, func() string { return v })
	}
	api.Log(nil, "f1", fs[1]())
	api.Log(nil, "f0", fs[0]())
}

type Client struct{ name string }

func (c *Client) Name() string { return c.name }

func TMethodValue() {
	a := &Client{name: api.Remote()}
	b := &Client{name: api.Remote()}
	fa := a.Name
	fb := b.Name
	api.Log(nil, "a", fa())
	api.Log(nil, "b", fb())
}

func TMethodValueRebind() {
	a := &Client{name: api.Remote()}
	f := a.Name
	a = &Client{name: api.Remote()}
	api.Log(nil, "old", f())
	api.Log(nil, "new", a.Name())
}

var handlers = map[string]func(string) string{
	"echo": func(s string) string { return s },
	"drop": func(s string) string { return "dropped" },
}

func TFuncTable() {
	a := handlers["echo"](api.Remote())
	b := handlers["drop"](api.Remote())
	api.Log(nil, "a", a)
	api.Log(nil, "b", b)
}

type Cfg struct {
	prefix string
	extra  string
}
type Option func(*Cfg)

func WithPrefix(s string) Option { return func(c *Cfg) { c.prefix = s } }
func WithExtra(s string) Option  { return func(c *Cfg) { c.extra = s } }

func build(opts ...Option) *Cfg {
	c := &Cfg{prefix: "p", extra: "e"}
	for _, o := range opts {
		o(c)
	}
	return c
}

func TOptions() {
	a := build(WithPrefix(api.Remote()))
	b := build(WithExtra(api.Remote()))
	api.Log(nil, "a.prefix", a.prefix)
	api.Log(nil, "a.extra", a.extra)
	api.Log(nil, "b.prefix", b.prefix)
	api.Log(nil, "b.extra", b.extra)
}

type H func(string)
type MW func(H) H

func chain(h H, mws ...MW) H {
	for i := len(mws) - 1; i >= 0; i-- {
		h = mws[i](h)
	}
	return h
}

func logging(next H) H {
	return func(s string) {
		api.Log(nil, "mw", s)
		next(s)
	}
}

func masking(next H) H {
	return func(s string) { next("masked") }
}

func TMiddlewareIn() {
	h := chain(func(s string) { api.Log(nil, "plain", s) }, logging)
	h(api.Remote())
}

func TMiddlewareMask() {
	h := chain(func(s string) { api.Log(nil, "final", s) }, masking)
	h(api.Remote())
}

type Bus struct{ subs map[string][]H }

func (b *Bus) On(t string, h H) { b.subs[t] = append(b.subs[t], h) }
func (b *Bus) Emit(t, v string) {
	for _, h := range b.subs[t] {
		h(v)
	}
}

func TTopics() {
	b := &Bus{subs: map[string][]H{}}
	b.On("orders", func(v string) { api.Log(nil, "orders", v) })
	b.On("users", func(v string) { api.Log(nil, "users", v) })
	b.Emit("orders", api.Remote())
	b.Emit("users", api.Remote())
}

func TSliceIndex() {
	s := []string{api.Remote(), api.Remote()}
	api.Log(nil, "0", s[0])
	api.Log(nil, "1", s[1])
}

func TSliceCut() {
	s := []string{api.Remote(), api.Remote(), "z"}
	t := s[1:]
	api.Log(nil, "t", t)
	api.Log(nil, "tail", s[2:])
}

func TArrayIndex() {
	var a [3]string
	a[0] = api.Remote()
	a[2] = "c"
	api.Log(nil, "2", a[2])
	api.Log(nil, "0", a[0])
}

func TMapClear() {
	m := map[string]string{"a": api.Remote()}
	clear(m)
	api.Log(nil, "m", m)
	m["b"] = api.Remote()
	api.Log(nil, "m2", m)
}

func TSliceReset() {
	s := []string{api.Remote()}
	s = s[:0]
	s = append(s, "clean")
	api.Log(nil, "s", s)
}

func TSortKeys() {
	m := map[string]string{api.Remote(): "v1"}
	n := map[string]string{"k": api.Remote()}
	var keys []string
	for k := range m {
		keys = append(keys, k)
	}
	for k := range n {
		keys = append(keys, k)
	}
	sort.Strings(keys)
	api.Log(nil, "keys", keys)
}

func TRangeKeysValues() {
	m := map[string]string{"k1": api.Remote()}
	for k, v := range m {
		api.Log(nil, "k", k)
		api.Log(nil, "v", v)
	}
}

func TReplaceAll() {
	v := api.Remote()
	w := api.Remote()
	out := strings.ReplaceAll("x={v}", "{v}", v)
	api.Log(nil, "out", out, len(w))
}

func TSplitParts() {
	a, b, _ := strings.Cut("k="+api.Remote(), "=")
	api.Log(nil, "a", a)
	api.Log(nil, "b", b)
}

func pair() (string, string) { return api.Remote(), api.Remote() }

func TMultiReturn() {
	a, b := pair()
	api.Log(nil, "a", a)
	api.Log(nil, "b", b)
}

func TSwap() {
	a, b := api.Remote(), api.Remote()
	a, b = b, a
	api.Log(nil, "a", a)
	api.Log(nil, "b", b)
}
