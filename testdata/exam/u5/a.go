package u5

import (
	"bytes"
	"context"
	"encoding/json"
	"io"
	"net/http"
	"net/http/httptest"
	"strings"

	"example.com/exam/api"
)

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

func newReq() *http.Request { return httptest.NewRequest("GET", "/", nil) }

func TMiddlewareCtx() {
	auth(http.HandlerFunc(h2)).ServeHTTP(httptest.NewRecorder(), newReq())
}

type F func(context.Context)

func h3(ctx context.Context) {
	v, _ := ctx.Value(kA{}).(string)
	api.Log(nil, "ctx3", v)
}

func auth3(next F) F {
	return func(ctx context.Context) { next(context.WithValue(ctx, kA{}, api.Remote())) }
}

func TMiddlewareOwn() { auth3(h3)(context.Background()) }

type H interface{ Do(context.Context) }
type HF func(context.Context)

func (f HF) Do(c context.Context) { f(c) }

func h4(ctx context.Context) {
	v, _ := ctx.Value(kA{}).(string)
	api.Log(nil, "ctx4", v)
}

func auth4(next H) H {
	return HF(func(ctx context.Context) { next.Do(context.WithValue(ctx, kA{}, api.Remote())) })
}

func TMiddlewareOwnIface() { auth4(HF(h4)).Do(context.Background()) }

func h5(w http.ResponseWriter, r *http.Request) { api.Log(nil, "h5", r.Header.Get("V")) }

func wrap(next http.Handler) http.Handler {
	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		r.Header.Set("V", api.Remote())
		next.ServeHTTP(w, r)
	})
}

func TMiddlewareHeader() { wrap(http.HandlerFunc(h5)).ServeHTTP(nil, newReq()) }

func TNextDirect() {
	var next http.Handler = http.HandlerFunc(h6)
	r := newReq()
	r.Header.Set("V", api.Remote())
	next.ServeHTTP(nil, r)
}
func h6(w http.ResponseWriter, r *http.Request) { api.Log(nil, "h6", r.Header.Get("V")) }

// encoders
type D struct{ ID string }

func TEncoderBuffer() {
	var b bytes.Buffer
	e := json.NewEncoder(&b)
	e.SetEscapeHTML(false)
	_ = e.Encode(D{ID: api.Remote()})
	api.Log(nil, "b", b.String())
}

func TEncoderBufferString() {
	var b bytes.Buffer
	e := json.NewEncoder(&b)
	e.SetEscapeHTML(false)
	_ = e.Encode(api.Remote())
	api.Log(nil, "b", b.String())
}

func TEncoderBuilder() {
	var b strings.Builder
	e := json.NewEncoder(&b)
	e.SetEscapeHTML(false)
	_ = e.Encode(D{ID: api.Remote()})
	api.Log(nil, "b", b.String())
}

func TEncoderRecorder() {
	w := httptest.NewRecorder()
	e := json.NewEncoder(w)
	e.SetEscapeHTML(false)
	_ = e.Encode(D{ID: api.Remote()})
	api.Log(nil, "b", w.Body.String())
}

func TEncoderEscapeOff() {
	var b bytes.Buffer
	e := json.NewEncoder(&b)
	e.SetEscapeHTML(false)
	_ = e.Encode(D{ID: api.Remote()})
	api.Log(nil, "b", b.String())
}

func write(w io.Writer, v string) { _, _ = io.WriteString(w, v) }

func TWriterParam() {
	var b bytes.Buffer
	write(&b, api.Remote())
	api.Log(nil, "b", b.String())
}
