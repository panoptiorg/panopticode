package s1

import (
	"bytes"
	"container/heap"
	"container/list"
	"encoding/base64"
	"errors"
	"fmt"
	"io"
	"net/http"
	"net/url"
	"strings"
	"sync"
	"sync/atomic"
	"time"

	"example.com/exam/api"
)

type Store struct{ m map[string]string }

func (s *Store) All() func(func(string, string) bool) {
	return func(yield func(string, string) bool) {
		for k, v := range s.m {
			if !yield(k, v) {
				return
			}
		}
	}
}

func TIterMethod() {
	s := &Store{m: map[string]string{"k": api.Remote()}}
	for _, v := range s.All() {
		api.Log(nil, "v", v)
	}
}

func TSyncMap() {
	var m sync.Map
	m.Store("a", api.Remote())
	v, ok := m.Load("a")
	api.Log(nil, "v", v, ok)
}

func TSyncMapRange() {
	var m sync.Map
	m.Store("a", api.Remote())
	m.Range(func(k, v any) bool {
		api.Log(nil, "kv", k, v)
		return true
	})
}

func TSyncPool() {
	p := sync.Pool{New: func() any { return &bytes.Buffer{} }}
	b := p.Get().(*bytes.Buffer)
	b.Reset()
	b.WriteString(api.Remote())
	api.Log(nil, "b", b.String())
	p.Put(b)
}

func TAtomicValue() {
	var v atomic.Value
	v.Store(api.Remote())
	s, _ := v.Load().(string)
	api.Log(nil, "s", s)
}

type cfg struct{ key string }

func TAtomicPointer() {
	var p atomic.Pointer[cfg]
	p.Store(&cfg{key: api.Remote()})
	api.Log(nil, "s", p.Load().key)
}

func TList() {
	l := list.New()
	l.PushBack(api.Remote())
	for e := l.Front(); e != nil; e = e.Next() {
		api.Log(nil, "e", e.Value)
	}
}

type pq []string

func (p pq) Len() int           { return len(p) }
func (p pq) Less(i, j int) bool { return p[i] < p[j] }
func (p pq) Swap(i, j int)      { p[i], p[j] = p[j], p[i] }
func (p *pq) Push(x any)        { *p = append(*p, x.(string)) }
func (p *pq) Pop() any          { o := *p; x := o[len(o)-1]; *p = o[:len(o)-1]; return x }

func THeap() {
	p := &pq{}
	heap.Push(p, api.Remote())
	api.Log(nil, "top", heap.Pop(p))
}

func TMethodValue() {
	s := &Store{m: map[string]string{}}
	f := s.Set
	f("a", api.Remote())
	api.Log(nil, "m", s.m["a"])
}
func (s *Store) Set(k, v string) { s.m[k] = v }

func TMethodExpr() {
	s := &Store{m: map[string]string{}}
	f := (*Store).Set
	f(s, "a", api.Remote())
	api.Log(nil, "m", s.m["a"])
}

func TDeferArgs() {
	v := "init"
	defer api.Log(nil, "deferred", v)
	v = api.Remote()
	api.Log(nil, "now", v)
}

func TDeferClosure() {
	v := "init"
	defer func() { api.Log(nil, "deferred", v) }()
	v = api.Remote()
}

func named() (out string) {
	defer func() { out = "[" + out + "]" }()
	return api.Remote()
}
func TNamedDefer() { api.Log(nil, "o", named()) }

func replaced() (out string) {
	defer func() { out = "safe" }()
	out = api.Remote()
	return
}
func TDeferReplace() { api.Log(nil, "o", replaced()) }

func TCopy() {
	src := []string{api.Remote()}
	dst := make([]string, 1)
	copy(dst, src)
	api.Log(nil, "d", dst)
}

func TAppendAlias() {
	a := make([]string, 0, 2)
	b := append(a, api.Remote())
	api.Log(nil, "a", a)
	api.Log(nil, "b", b)
}

func TSubslice() {
	a := []string{"x", api.Remote()}
	api.Log(nil, "head", a[:1])
}

func TBase64() {
	e := base64.StdEncoding.EncodeToString([]byte(api.Remote()))
	d, _ := base64.StdEncoding.DecodeString(e)
	api.Log(nil, "d", string(d))
}

func TURLValues() {
	q := url.Values{}
	q.Set("token", api.Remote())
	q.Add("q", "x")
	api.Log(nil, "q", q.Encode()[:0])
	api.Log(nil, "raw", q.Get("q"))
}

func THeader() {
	h := http.Header{}
	h.Set("Authorization", api.Remote())
	h.Set("Accept", "json")
	api.Log(nil, "accept", h.Get("Accept"))
	api.Log(nil, "auth", h.Get("authorization"))
}

func TWriter() {
	var b bytes.Buffer
	writeTo(&b, api.Remote())
	api.Log(nil, "b", b.String())
}
func writeTo(w io.Writer, s string) { fmt.Fprintln(w, "v", s) }

type countW struct{ n int }

func (c *countW) Write(p []byte) (int, error) { c.n += len(p); return len(p), nil }

func TCountWriter() {
	c := &countW{}
	writeTo(c, api.Remote())
	api.Log(nil, "c", *c)
}

func TReader() {
	r := strings.NewReader(api.Remote())
	b, _ := io.ReadAll(r)
	api.Log(nil, "b", string(b))
}

func TTimer() {
	done := make(chan struct{})
	v := api.Remote()
	time.AfterFunc(time.Millisecond, func() {
		api.Log(nil, "v", v)
		close(done)
	})
	<-done
}

func TAfterStopped() {
	v := api.Remote()
	t := time.AfterFunc(time.Hour, func() { api.Log(nil, "v", v) })
	t.Stop()
}

func TAnonStruct() {
	rows := []struct{ k, v string }{{"a", api.Remote()}, {api.Remote(), "b"}}
	for _, r := range rows {
		api.Log(nil, "v", r.v)
	}
}

func TFallthrough() {
	v := api.Remote()
	out := ""
	switch mode := "full"; mode {
	case "full":
		out = v
		fallthrough
	case "short":
		out += "!"
	case "none":
		api.Log(nil, "none", v)
	}
	api.Log(nil, "out", out)
}

func TShadow() {
	v := "outer"
	{
		v := api.Remote()
		_ = v
	}
	api.Log(nil, "v", v)
}

func TLoopCapture() {
	var fs []func()
	for _, s := range []string{api.Remote(), "z"} {
		fs = append(fs, func() { api.Log(nil, "s", s) })
	}
	fs[1]()
}

func TSwap() {
	a, b := api.Remote(), "clean"
	a, b = b, a
	api.Log(nil, "a", a)
	api.Log(nil, "b", b)
}

func TLastAssign() {
	v := api.Remote()
	api.Log(nil, "before", v)
	v = "clean"
	api.Log(nil, "after", v)
}

func TSentinelNamed() {
	var ErrX = errors.New("x")
	e := fmt.Errorf("%s: %w", api.Remote(), ErrX)
	api.Log(nil, "u", errors.Unwrap(e))
}

func TErrorfV() {
	e := fmt.Errorf("len %d", len(api.Remote()))
	api.Log(nil, "e", e)
}

func TSprintfT() {
	api.Log(nil, "t", fmt.Sprintf("%T %p", api.Remote(), &struct{}{}))
}

func TPrecision() {
	api.Log(nil, "t", fmt.Sprintf("%.0s|%[2]s", api.Remote(), "ok"))
}
