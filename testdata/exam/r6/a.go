package r6

import (
	"context"
	"crypto/sha256"
	"encoding/hex"
	"maps"
	"slices"
	"strings"
	"sync"

	"example.com/exam/api"
)

func TSlicesValues() {
	for v := range slices.Values([]string{api.Remote()}) {
		api.Log(nil, "v", v)
	}
}
func TSlicesAll() {
	for _, v := range slices.All([]string{api.Remote()}) {
		api.Log(nil, "v", v)
	}
}
func TMapsAll() {
	for _, v := range maps.All(map[int]string{1: api.Remote()}) {
		api.Log(nil, "v", v)
	}
}
func TSplitSeq() {
	for v := range strings.SplitSeq(api.Remote(), ",") {
		api.Log(nil, "v", v)
	}
}
func TMapsCollect() {
	m := maps.Collect(maps.All(map[int]string{1: api.Remote()}))
	api.Log(nil, "v", m)
}
func TSortedValues() {
	api.Log(nil, "v", slices.Sorted(slices.Values([]string{api.Remote()})))
}
func TChunk() {
	for c := range slices.Chunk([]string{api.Remote()}, 1) {
		api.Log(nil, "v", c)
	}
}
func TSyncMapRangeV() {
	var m sync.Map
	m.Store("a", api.Remote())
	var out []any
	m.Range(func(_, v any) bool {
		out = append(out, v)
		return true
	})
	api.Log(nil, "v", out)
}
func TSyncMapLoadOrStore() {
	var m sync.Map
	v, _ := m.LoadOrStore("a", api.Remote())
	api.Log(nil, "v", v)
}

// func values over a channel
func consume(c <-chan func()) {
	for f := range c {
		f()
	}
}
func TFuncChanParam() {
	c := make(chan func(), 1)
	v := api.Remote()
	c <- func() { api.Log(nil, "v", v) }
	close(c)
	consume(c)
}
func TFuncChanParamArg() {
	c := make(chan func(string), 1)
	done := make(chan bool)
	go run(c, done)
	c <- func(s string) { api.Log(nil, "v", s) }
	<-done
}
func run(c chan func(string), done chan bool) {
	f := <-c
	f(api.Remote())
	done <- true
}

type job struct{ fn func() }

func TJobChan() {
	c := make(chan job, 1)
	v := api.Remote()
	c <- job{func() { api.Log(nil, "v", v) }}
	(<-c).fn()
}

type msg struct {
	body string
	res  chan<- string
}

type msg2 struct {
	body string
	res  chan string
}

func TReplyBidi() {
	q := make(chan msg2, 1)
	res := make(chan string, 1)
	q <- msg2{api.Remote(), res}
	m := <-q
	m.res <- m.body
	api.Log(nil, "v", <-res)
}

// capture write through a stored function
var last string

type cb struct{ f func(string) }

func TStoredWritesGlobal() {
	c := cb{func(s string) { last = s }}
	c.f(api.Remote())
	api.Log(nil, "v", last)
}
func TRangeFuncsWrite() {
	var got []string
	fs := []func(string){func(s string) { got = append(got, s) }}
	for _, f := range fs {
		f(api.Remote())
	}
	api.Log(nil, "v", got)
}

type emitter struct{ on []func(string) }

func (e *emitter) emit(s string) {
	for _, f := range e.on {
		f(s)
	}
}
func TEmitterCollect() {
	var seen []string
	e := &emitter{}
	e.on = append(e.on, func(s string) { seen = append(seen, s) })
	e.emit(api.Remote())
	api.Log(nil, "v", seen)
}

type fakeRepo struct {
	SaveFn func(string) error
}

func (f fakeRepo) Save(s string) error { return f.SaveFn(s) }

type saver interface{ Save(string) error }

func register(s saver, n string) error { return s.Save(n) }

func TFakeRepo() {
	saved := map[string]bool{}
	_ = register(fakeRepo{SaveFn: func(n string) error { saved[n] = true; return nil }}, api.Remote())
	api.Log(nil, "v", saved)
}

// context collector
type k struct{}
type fields struct{ kv map[string]string }

func add(ctx context.Context, k2, v string) {
	if f, ok := ctx.Value(k{}).(*fields); ok {
		f.kv[k2] = v
	}
}
func TCtxFieldsMap() {
	f := &fields{kv: map[string]string{}}
	ctx := context.WithValue(context.Background(), k{}, f)
	add(ctx, "user", api.Remote())
	api.Log(nil, "v", f.kv)
}
func TCtxMapValue() {
	m := map[string]string{}
	ctx := context.WithValue(context.Background(), k{}, m)
	ctx.Value(k{}).(map[string]string)["u"] = api.Remote()
	api.Log(nil, "v", m)
}

// arrays
type row struct{ a string }

func TArrayStructs() {
	rs := [2]row{{api.Remote()}, {"x"}}
	for _, r := range rs {
		api.Log(nil, "v", r.a)
	}
}
func TArrayParam() {
	show([1]string{api.Remote()})
}
func show(a [1]string) { api.Log(nil, "v", a[0]) }

type grid struct{ c [2]string }

func TArrayFieldLit() {
	g := grid{c: [2]string{api.Remote(), "x"}}
	api.Log(nil, "v", g.c[0])
}
func TArrayFieldWhole() {
	g := grid{}
	g.c[0] = api.Remote()
	api.Log(nil, "v", g)
}
func TSha() {
	sum := sha256.Sum256([]byte(api.Remote()))
	api.Log(nil, "v", hex.EncodeToString(sum[:])[:0])
}

// overwrite
type U struct{ Pass, Name string }

func TOverwriteInLoop() {
	us := []*U{{Pass: api.Remote()}}
	for _, u := range us {
		u.Pass = ""
	}
	for _, u := range us {
		api.Log(nil, "v", u.Pass)
	}
}
func TZeroStruct() {
	u := &U{Pass: api.Remote()}
	*u = U{Name: "n"}
	api.Log(nil, "v", u.Pass)
}
func TReassignStruct() {
	u := U{Pass: api.Remote()}
	u = U{Name: "n"}
	api.Log(nil, "v", u)
}
func TSliceElemOverwrite() {
	s := []string{api.Remote()}
	s[0] = "***"
	api.Log(nil, "v", s)
}
func TMapElemOverwrite() {
	s := map[string]string{"p": api.Remote()}
	s["p"] = "***"
	api.Log(nil, "v", s)
}
