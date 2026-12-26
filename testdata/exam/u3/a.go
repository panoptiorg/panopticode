package u3

import (
	"context"
	"errors"
	"fmt"
	"net/http"
	"net/http/httptest"

	"example.com/exam/api"
)

type U struct{ N, T string }

func TValWriteAfterLog() {
	var u U
	api.Log(nil, "u", u)
	u.N = api.Remote()
}

func TValWriteAfterLogField() {
	var u U
	api.Log(nil, "u", u.N)
	u.N = api.Remote()
}

func TValOverwriteFieldRead() {
	var u U
	u.N = api.Remote()
	u.N = "***"
	api.Log(nil, "n", u.N)
}

func TPtrMaskHelperField() {
	u := &U{N: api.Remote()}
	mask(u)
	api.Log(nil, "n", u.N)
}

func TPtrMaskHelperWhole() {
	u := &U{N: api.Remote()}
	mask(u)
	api.Log(nil, "u", *u)
}

func mask(u *U) { u.N = "***" }

func TPtrMaskInline() {
	u := &U{N: api.Remote()}
	u.N = "***"
	api.Log(nil, "n", u.N)
}

func TPtrMaskMethod() {
	u := &U{N: api.Remote()}
	u.Redact()
	api.Log(nil, "u", *u)
}

func (u *U) Redact() { u.N = "" }

// send only channels
func TSendOnlyVar() {
	c := make(chan string, 1)
	var out chan<- string = c
	out <- api.Remote()
	api.Log(nil, "c", <-c)
}

func TSendOnlyGoroutine() {
	c := make(chan string)
	go func(out chan<- string) { out <- api.Remote() }(c)
	api.Log(nil, "c", <-c)
}

func produce(out chan<- string, vals ...string) {
	defer close(out)
	for _, v := range vals {
		out <- v
	}
}

func TSendOnlyProducer() {
	c := make(chan string, 1)
	go produce(c, api.Remote())
	for v := range c {
		api.Log(nil, "v", v)
	}
}

type sink struct{ out chan<- string }

func TSendOnlyField() {
	c := make(chan string, 1)
	s := &sink{out: c}
	s.out <- api.Remote()
	api.Log(nil, "c", <-c)
}

type res struct {
	v   string
	err error
}

func fetch(ch chan<- res) { ch <- res{v: api.Remote()} }

func TSendOnlyStruct() {
	ch := make(chan res, 1)
	go fetch(ch)
	r := <-ch
	api.Log(nil, "v", r.v)
}

// recover
func TRecoverErr() {
	defer func() {
		api.Log(nil, "r", recover())
	}()
	panic(errors.New(api.Remote()))
}

func TRecoverSprintf() {
	defer func() {
		if r := recover(); r != nil {
			api.Log(nil, "r", fmt.Sprint(r))
		}
	}()
	panic(fmt.Sprintf("bad id %s", api.Remote()))
}

// serve
func h1(w http.ResponseWriter, r *http.Request) { api.Log(nil, "a", r.Header.Get("V")) }

func newReq() *http.Request {
	req := httptest.NewRequest("GET", "/a", nil)
	req.Header.Set("V", api.Remote())
	return req
}

func TServeHandlerFuncCall() {
	h := http.HandlerFunc(h1)
	h(nil, newReq())
}

func TServeHandlerFuncServe() { http.HandlerFunc(h1).ServeHTTP(nil, newReq()) }

type kA struct{}

func h2(w http.ResponseWriter, r *http.Request) {
	v, _ := r.Context().Value(kA{}).(string)
	api.Log(nil, "ctx", v)
}

func auth(next http.Handler) http.Handler {
	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		next.ServeHTTP(w, r.WithContext(context.WithValue(r.Context(), kA{}, api.Remote())))
	})
}

func TServeMiddlewareCtx() {
	auth(http.HandlerFunc(h2)).ServeHTTP(httptest.NewRecorder(), httptest.NewRequest("GET", "/", nil))
}

type Handler interface{ Serve(v string) }
type impl struct{}

func (impl) Serve(v string) { api.Log(nil, "s", v) }

func TOwnIfaceServe() {
	var h Handler = impl{}
	h.Serve(api.Remote())
}

// dynamic methods
type Card struct{ num, last4 string }

func (c Card) String() string { return "card **" + c.last4 }

func TStringerPartial() {
	c := Card{num: api.Remote(), last4: api.Remote()}
	api.Log(nil, "c", c)
}

func TStringerSprint() {
	c := Card{num: api.Remote(), last4: "x"}
	api.Log(nil, "c", fmt.Sprint(c))
}

func TStringerExplicit() {
	c := Card{num: api.Remote(), last4: "x"}
	api.Log(nil, "c", c.String())
}

type MyErr struct {
	Public, internal string
}

func (e *MyErr) Error() string { return e.Public }

func TErrorMethodExplicit() {
	e := &MyErr{Public: "no", internal: api.Remote()}
	api.Log(nil, "c", e.Error())
}

func TErrorMethodImplicit() {
	var e error = &MyErr{Public: "no", internal: api.Remote()}
	api.Log(nil, "c", e)
}

func TErrorfOfError() {
	var e error = &MyErr{Public: "no", internal: api.Remote()}
	api.Log(nil, "c", fmt.Sprintf("failed: %v", e))
}

type Dto struct {
	ID  string `json:"id"`
	Pwd string `json:"-"`
}

// slice indices
func TSliceNeighborString() {
	args := []string{"cmd", api.Remote()}
	api.Log(nil, "a0", args[0])
}

func TSliceNeighborRange() {
	args := []string{"cmd", api.Remote()}
	api.Log(nil, "a0", args[:1])
}

func TSliceNeighborStructs() {
	s := []U{{N: api.Remote()}, {N: "z"}}
	api.Log(nil, "1", s[1].N)
}

// ctx pointer keys
type ctxKey struct{ name string }

var userKey, traceKey = &ctxKey{"user"}, &ctxKey{"trace"}

func TCtxPtrKeys() {
	ctx := context.WithValue(context.Background(), userKey, api.Remote())
	ctx = context.WithValue(ctx, traceKey, "t")
	v, _ := ctx.Value(traceKey).(string)
	api.Log(nil, "v", v)
}

type k1 struct{}
type k2 struct{}

func TCtxEmptyKeys() {
	ctx := context.WithValue(context.Background(), k1{}, api.Remote())
	ctx = context.WithValue(ctx, k2{}, "t")
	v, _ := ctx.Value(k2{}).(string)
	api.Log(nil, "v", v)
}

func TCtxEmptyKeysTwoSources() {
	ctx := context.WithValue(context.Background(), k1{}, api.Remote())
	ctx = context.WithValue(ctx, k2{}, api.Remote())
	v, _ := ctx.Value(k2{}).(string)
	api.Log(nil, "v", v)
}
