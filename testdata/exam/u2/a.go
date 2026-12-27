package u2

import (
	"context"
	"net/http"
	"net/http/httptest"
	"strings"
	"sync"

	"example.com/exam/api"
)

func send(out chan<- string, v string) { out <- v }

func TChanSendHelper() {
	c := make(chan string, 1)
	send(c, api.Remote())
	api.Log(nil, "c", <-c)
}

func sendBi(out chan string, v string) { out <- v }

func TChanSendBiHelper() {
	c := make(chan string, 1)
	sendBi(c, api.Remote())
	api.Log(nil, "c", <-c)
}

func recv(in <-chan string) string { return <-in }

func TChanRecvHelper() {
	c := make(chan string, 1)
	c <- api.Remote()
	api.Log(nil, "c", recv(c))
}

func recvBi(in chan string) string { return <-in }

func TChanRecvBiHelper() {
	c := make(chan string, 1)
	c <- api.Remote()
	api.Log(nil, "c", recvBi(c))
}

func TChanDirVar() {
	c := make(chan string, 1)
	var in <-chan string = c
	c <- api.Remote()
	api.Log(nil, "c", <-in)
}

func gen(v string) <-chan string {
	c := make(chan string, 1)
	c <- v
	close(c)
	return c
}

func TChanGenerator() {
	for v := range gen(api.Remote()) {
		api.Log(nil, "v", v)
	}
}

func relay(in <-chan string) <-chan string {
	out := make(chan string, 1)
	out <- <-in
	return out
}

func TChanStage() {
	api.Log(nil, "v", <-relay(gen(api.Remote())))
}

type W struct {
	in  chan string
	out chan string
}

func (w *W) run() {
	for v := range w.in {
		w.out <- v
	}
}

func TChanWorkerStruct() {
	w := &W{in: make(chan string, 1), out: make(chan string, 1)}
	go w.run()
	w.in <- api.Remote()
	api.Log(nil, "v", <-w.out)
}

func TArrPlain() {
	var a [2]string
	a[0] = api.Remote()
	api.Log(nil, "a", a)
}

func TArrParam() {
	var a [2]string
	a[0] = api.Remote()
	logArr(a)
}
func logArr(a [2]string) { api.Log(nil, "a", a) }

func TArrElemThenRange() {
	var a [2]string
	a[0] = api.Remote()
	for _, v := range a {
		api.Log(nil, "v", v)
	}
}

func TArrSliced() {
	var a [2]string
	a[0] = api.Remote()
	api.Log(nil, "a", strings.Join(a[:], ","))
}

func handle(r *http.Request) { api.Log(nil, "h", r.Header.Get("V")) }

func TReqPlainCall() {
	req := httptest.NewRequest("GET", "/a", nil)
	req.Header.Set("V", api.Remote())
	handle(req)
}

func handle2(w http.ResponseWriter, r *http.Request) { api.Log(nil, "h2", r.Header.Get("V")) }

func TReqHandlerSig() {
	req := httptest.NewRequest("GET", "/a", nil)
	req.Header.Set("V", api.Remote())
	handle2(nil, req)
}

type Msg struct{ V string }

func handle3(w http.ResponseWriter, m *Msg) { api.Log(nil, "h3", m.V) }

func TMsgHandlerSig() {
	handle3(nil, &Msg{V: api.Remote()})
}

func handle4(ctx context.Context, m *Msg) { api.Log(nil, "h4", m.V) }

func TMsgCtxSig() {
	handle4(context.Background(), &Msg{V: api.Remote()})
}

func TRecoverString() {
	defer func() {
		r := recover()
		s, _ := r.(string)
		api.Log(nil, "s", s)
	}()
	panic(api.Remote())
}

func TOnceDo() {
	var once sync.Once
	v := "a"
	once.Do(func() { v = api.Remote() })
	api.Log(nil, "v", v)
}

func TOnceTwice() {
	var once sync.Once
	v := ""
	once.Do(func() { v = "first" })
	once.Do(func() { v = api.Remote() })
	api.Log(nil, "v", v)
}

type kA struct{}
type kB struct{}

func withA(ctx context.Context, v string) context.Context { return context.WithValue(ctx, kA{}, v) }
func fromB(ctx context.Context) string {
	s, _ := ctx.Value(kB{}).(string)
	return s
}

func TCtxAccessors() {
	ctx := withA(context.Background(), api.Remote())
	ctx = context.WithValue(ctx, kB{}, "tr")
	api.Log(nil, "b", fromB(ctx))
}
