package p5

import (
	"context"
	"fmt"
	"log"
	"maps"
	"net/http"
	"net/http/httptest"
	"net/url"
	"slices"
	"strings"
	"sync/atomic"
	"time"

	"example.com/exam/api"
	"example.com/exam/p5/store"
)

var _ = log.Print
var _ = time.Second

func TPrivateField() {
	r := store.New(api.Remote(), api.Remote())
	api.Log(nil, "pub", r.Public)
	api.Log(nil, "sec", r.Secret())
}

func TMasked() {
	r := store.New(api.Remote(), api.Remote())
	api.Log(nil, "masked", *r.Masked())
}

func TTwoStores() {
	a, b := store.NewMem(), store.NewMem()
	a.Save("x", store.New(api.Remote(), ""))
	b.Save("x", store.New(api.Remote(), ""))
	api.Log(nil, "a", *a.Load("x"))
	api.Log(nil, "b", *b.Load("x"))
}

func TGlobals() {
	store.Default = api.Remote()
	store.Last = api.Remote()
	api.Log(nil, "default", store.Default)
	api.Log(nil, "last", store.Last)
}

var current string

func set(v string) { current = v }

func TGlobalOverwrite() {
	set(api.Remote())
	set("idle")
	api.Log(nil, "current", current)
}

func TGlobalBeforeWrite() {
	var cell = &holder{}
	read := func() { api.Log(nil, "cell", cell.v) }
	read()
	cell.v = api.Remote()
}

type holder struct{ v string }

func THeaders() {
	h := http.Header{}
	h.Set("Authorization", api.Remote())
	h.Set("X-Request-Id", api.Remote())
	api.Log(nil, "rid", h.Get("X-Request-Id"))
}

func THeaderDel() {
	h := http.Header{}
	h.Set("Authorization", api.Remote())
	h.Set("X-Id", api.Remote())
	h.Del("Authorization")
	api.Log(nil, "h", h)
}

func TURLValues() {
	q := url.Values{}
	q.Set("token", api.Remote())
	q.Set("id", api.Remote())
	api.Log(nil, "id", q.Get("id"))
}

func TURLParts() {
	u := &url.URL{Scheme: "https", Host: "h", Path: "/p/" + api.Remote(), RawQuery: "k=" + api.Remote()}
	api.Log(nil, "path", u.Path)
	api.Log(nil, "host", u.Host)
}

func TRequestContext() {
	r := httptest.NewRequest("GET", "/x", nil)
	r.Header.Set("A", api.Remote())
	type k struct{}
	r2 := r.WithContext(context.WithValue(r.Context(), k{}, "c"))
	v, _ := r2.Context().Value(k{}).(string)
	api.Log(nil, "ctx", v)
	api.Log(nil, "hdr", r2.Header.Get("A"))
}

func THandler() {
	mux := http.NewServeMux()
	mux.HandleFunc("/a", func(w http.ResponseWriter, r *http.Request) {
		api.Log(nil, "a", r.Header.Get("V"))
	})
	mux.HandleFunc("/b", func(w http.ResponseWriter, r *http.Request) {
		api.Log(nil, "b", r.Header.Get("V"))
	})
	req := httptest.NewRequest("GET", "/a", nil)
	req.Header.Set("V", api.Remote())
	mux.ServeHTTP(httptest.NewRecorder(), req)
}

func TRecorder() {
	w1, w2 := httptest.NewRecorder(), httptest.NewRecorder()
	fmt.Fprint(w1, api.Remote())
	fmt.Fprint(w2, "ok")
	api.Log(nil, "w1", w1.Body.String())
	api.Log(nil, "w2", w2.Body.String())
}

func TAtomicValue() {
	var a, b atomic.Value
	a.Store(api.Remote())
	b.Store(api.Remote())
	api.Log(nil, "a", a.Load())
}

func TAtomicSwap() {
	var a atomic.Value
	a.Store(api.Remote())
	a.Store("clean")
	api.Log(nil, "a", a.Load())
}

func TSlicesPkg() {
	s := []string{api.Remote()}
	c := slices.Clone(s)
	c[0] = "clean"
	api.Log(nil, "s", s)
	api.Log(nil, "c", c)
}

func TMapsClone() {
	m := map[string]string{"a": api.Remote()}
	c := maps.Clone(m)
	c["b"] = api.Remote()
	api.Log(nil, "m", m)
	api.Log(nil, "c", c)
}

func TElemOverwrite() {
	s := []string{api.Remote()}
	s[0] = "***"
	api.Log(nil, "s", s)
}

func TMapOverwrite() {
	m := map[string]string{}
	m["pw"] = api.Remote()
	m["pw"] = "***"
	api.Log(nil, "m", m)
}

func TPointerOverwrite() {
	v := api.Remote()
	p := &v
	*p = "***"
	api.Log(nil, "v", v)
}

func TPointerTwo() {
	a, b := api.Remote(), api.Remote()
	p := &a
	api.Log(nil, "p1", *p)
	p = &b
	api.Log(nil, "p2", *p)
}

func TIterFunc() {
	seq := func(v string) func(func(string) bool) {
		return func(yield func(string) bool) { yield(v) }
	}
	for x := range seq(api.Remote()) {
		api.Log(nil, "x", x)
	}
	for y := range seq(api.Remote()) {
		api.Log(nil, "y", y)
	}
}

func TSprintVerbs() {
	v := api.Remote()
	a := fmt.Sprintf("%d items", len(v))
	b := fmt.Sprintf("type %T", v)
	c := fmt.Sprintf("%.0s|", v)
	api.Log(nil, "abc", a, b, c)
}

func TBuilderJoin() {
	parts := []string{"a", "b"}
	secret := api.Remote()
	out := strings.Join(parts, ",")
	api.Log(nil, "out", out)
	api.Log(nil, "secret", strings.Repeat(secret, 0))
}
