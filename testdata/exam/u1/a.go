package u1

import (
	"context"
	"errors"
	"fmt"
	"net/http"
	"net/http/httptest"
	"sync"

	"example.com/exam/api"
)

// arrays
func TArrToVar() {
	var a [2]string
	a[0] = api.Remote()
	b := a
	api.Log(nil, "b", b)
}

func TArrSprint() {
	var a [2]string
	a[0] = api.Remote()
	api.Log(nil, "s", fmt.Sprint(a))
}

func TArrReturn() { api.Log(nil, "a", mkArr()) }
func mkArr() (a [2]string) {
	a[1] = api.Remote()
	return
}

func TArrAsAny() {
	var a [2]string
	a[0] = api.Remote()
	var x any = a
	api.Log(nil, "x", x)
}

type pairT struct{ k, v string }

func TArrOfStruct() {
	var a [2]pairT
	a[0].v = api.Remote()
	api.Log(nil, "a", a)
}

func TArrByPtr() {
	var a [2]string
	a[0] = api.Remote()
	p := &a
	api.Log(nil, "a", *p)
}

func TArrInStruct() {
	var s struct{ a [2]string }
	s.a[0] = api.Remote()
	api.Log(nil, "s", s)
}

// recover
func TRecoverDirect() {
	func() {
		defer func() {
			if r := recover(); r != nil {
				api.Log(nil, "r", r)
			}
		}()
		panic(api.Remote())
	}()
}

func guard(f func()) (err error) {
	defer func() {
		if r := recover(); r != nil {
			err = fmt.Errorf("%v", r)
		}
	}()
	f()
	return
}

func TRecoverHelper() {
	v := api.Remote()
	err := guard(func() { panic("bad " + v) })
	api.Log(nil, "err", err)
}

// pipelines
func fwd(in <-chan string, out chan<- string) { out <- <-in }

func TSameWorkerTwice() {
	in1, out1 := make(chan string, 1), make(chan string, 1)
	in2, out2 := make(chan string, 1), make(chan string, 1)
	in1 <- api.Remote()
	in2 <- api.Remote()
	fwd(in1, out1)
	fwd(in2, out2)
	api.Log(nil, "1", <-out1)
	api.Log(nil, "2", <-out2)
}

func TWorkerOnce() {
	in1, out1 := make(chan string, 1), make(chan string, 1)
	in1 <- api.Remote()
	fwd(in1, out1)
	api.Log(nil, "1", <-out1)
}

func drain(in <-chan string, out chan<- string, wg *sync.WaitGroup) {
	defer wg.Done()
	for v := range in {
		out <- v
	}
}

func TGoRangeWorkerOnce() {
	var wg sync.WaitGroup
	in, out := make(chan string, 1), make(chan string, 1)
	wg.Add(1)
	go drain(in, out, &wg)
	in <- api.Remote()
	close(in)
	wg.Wait()
	api.Log(nil, "1", <-out)
}

func TGoRangeWorkerClosure() {
	var wg sync.WaitGroup
	in, out := make(chan string, 1), make(chan string, 1)
	wg.Add(1)
	go func() {
		defer wg.Done()
		for v := range in {
			out <- v
		}
	}()
	in <- api.Remote()
	close(in)
	wg.Wait()
	api.Log(nil, "1", <-out)
}

// copies
type U struct{ N, T string }

func TCopyDeref() {
	a := &U{}
	b := *a
	a.N = api.Remote()
	api.Log(nil, "b", b)
}

func TCopyIntoMap() {
	a := U{}
	m := map[string]U{"k": a}
	a.N = api.Remote()
	api.Log(nil, "m", m)
}

func TCopyIntoArg() {
	a := U{}
	keep := snapshot(a)
	a.N = api.Remote()
	api.Log(nil, "keep", keep)
}
func snapshot(u U) U { return u }

// overwrite
func TOverwriteWholeVar() {
	u := U{N: api.Remote()}
	u = U{N: "x"}
	api.Log(nil, "u", u)
}

func TOverwriteValueField() {
	u := U{}
	u.N = api.Remote()
	u.N = "***"
	api.Log(nil, "u", u)
}

func TOverwritePtrWhole() {
	u := &U{}
	u.N = api.Remote()
	u.N = "***"
	api.Log(nil, "u", *u)
}

func TMaskByHelper() {
	u := &U{N: api.Remote()}
	mask(u)
	api.Log(nil, "n", u.N)
}
func mask(u *U) { u.N = "***" }

func TMaskCopyReturned() {
	u := masked(U{N: api.Remote()})
	api.Log(nil, "u", u)
}
func masked(u U) U { u.N = "***"; return u }

// read before write
func TCalleeBeforeWrite() {
	u := &U{}
	logN(u)
	u.N = api.Remote()
}
func logN(u *U) { api.Log(nil, "n", u.N) }

func TCapturedBeforeWrite() {
	v := "a"
	defer func() { _ = v }()
	api.Log(nil, "v", v)
	v = api.Remote()
}

func TAddressTakenBeforeWrite() {
	v := "a"
	p := &v
	api.Log(nil, "v", v)
	*p = api.Remote()
}

// ctx
type kA struct{}
type kB struct{}

func TCtxStructKeys() {
	ctx := context.WithValue(context.Background(), kA{}, api.Remote())
	api.Log(nil, "b", ctx.Value(kB{}))
}

type ck string

func TCtxStringKeys() {
	ctx := context.WithValue(context.Background(), ck("a"), api.Remote())
	api.Log(nil, "b", ctx.Value(ck("b")))
}

type ki int

func TCtxIntKeys() {
	ctx := context.WithValue(context.Background(), ki(1), api.Remote())
	api.Log(nil, "b", ctx.Value(ki(2)))
}

var keyX, keyY = &struct{ n string }{"x"}, &struct{ n string }{"y"}

func TCtxVarKeys() {
	ctx := context.WithValue(context.Background(), keyX, api.Remote())
	api.Log(nil, "b", ctx.Value(keyY))
}

// keys
func TSliceLitConstNeighbor() {
	s := []string{api.Remote(), "z"}
	api.Log(nil, "s1", s[1])
}

func TSliceLitTwoSources() {
	s := []string{api.Remote(), api.Remote()}
	api.Log(nil, "s1", s[1])
}

func TSliceAssignConstNeighbor() {
	s := make([]string, 2)
	s[0] = api.Remote()
	s[1] = "z"
	api.Log(nil, "s1", s[1])
}

func TSliceEmptyNeighbor() {
	s := make([]string, 2)
	s[0] = api.Remote()
	api.Log(nil, "s1", s[1])
}

func TMapConstNeighbor() {
	m := map[string]string{"a": api.Remote(), "b": "z"}
	api.Log(nil, "b", m["b"])
}

func TMapMissingKey() {
	m := map[string]string{"a": api.Remote()}
	api.Log(nil, "b", m["b"])
}

func lookup(m map[string]string, k string) string { return m[k] }

func TMapReadByHelper() {
	m := map[string]string{"a": api.Remote(), "b": "z"}
	api.Log(nil, "b", lookup(m, "b"))
}

func store(m map[string]string, k, v string) { m[k] = v }

func TMapWriteByHelper() {
	m := map[string]string{}
	store(m, "a", api.Remote())
	store(m, "b", "z")
	api.Log(nil, "b", m["b"])
}

func THeaderDirect() {
	h := http.Header{}
	h.Set("A", api.Remote())
	h.Set("B", "z")
	api.Log(nil, "b", h.Get("B"))
}

// loop worker on func slice
func TFuncSlice() {
	a := api.Remote()
	fs := []func() string{func() string { return a }, func() string { return "b" }}
	api.Log(nil, "f1", fs[1]())
}

// middleware
type H func(string)

func masking(next H) H { return func(string) { next("masked") } }

func TWrapDirect() {
	h := masking(func(s string) { api.Log(nil, "final", s) })
	h(api.Remote())
}

func TWrapLoop() {
	var h H = func(s string) { api.Log(nil, "final", s) }
	for _, m := range []func(H) H{masking} {
		h = m(h)
	}
	h(api.Remote())
}

// handler through ServeHTTP
func TServeDirect() {
	h := http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		api.Log(nil, "a", r.Header.Get("V"))
	})
	req := httptest.NewRequest("GET", "/a", nil)
	req.Header.Set("V", api.Remote())
	h.ServeHTTP(httptest.NewRecorder(), req)
}

type srv struct{}

func (srv) ServeHTTP(w http.ResponseWriter, r *http.Request) { api.Log(nil, "s", r.Header.Get("V")) }

func TServeMethod() {
	req := httptest.NewRequest("GET", "/a", nil)
	req.Header.Set("V", api.Remote())
	srv{}.ServeHTTP(nil, req)
}

func TServeViaIface() {
	var h http.Handler = srv{}
	req := httptest.NewRequest("GET", "/a", nil)
	req.Header.Set("V", api.Remote())
	h.ServeHTTP(nil, req)
}

func TServeMux() {
	mux := http.NewServeMux()
	mux.Handle("/a", srv{})
	req := httptest.NewRequest("GET", "/a", nil)
	req.Header.Set("V", api.Remote())
	mux.ServeHTTP(httptest.NewRecorder(), req)
}

// struct field flag
type Svc struct{ debug bool }

func (s *Svc) Do(v string) {
	if s.debug {
		api.Log(nil, "dbg", v)
	}
}

func TFieldFlag() {
	s := &Svc{debug: false}
	s.Do(api.Remote())
}

type repo struct{ fail bool }

func (r *repo) Get() error {
	if r.fail {
		return errors.New("q " + api.Remote())
	}
	return nil
}

func TFieldFlagErr() {
	api.Log(nil, "e", (&repo{}).Get())
}

// verbs
func TVerbLen()  { api.Log(nil, "a", fmt.Sprintf("%d", len(api.Remote()))) }
func TVerbType() { api.Log(nil, "a", fmt.Sprintf("%T", api.Remote())) }
func TVerbZero() { api.Log(nil, "a", fmt.Sprintf("%.0s", api.Remote())) }
