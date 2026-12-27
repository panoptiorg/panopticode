package red2

import (
	"bufio"
	"bytes"
	"context"
	"encoding/json"
	"fmt"
	"io"
	"iter"
	"strings"
	"sync"

	"example.com/exam/api"
)

// arrays
type key [1]string

func T_arrAny() {
	a := [1]string{api.Remote()}
	var x any = a
	api.Log(nil, "a", x)
}
func T_arrSprintf() {
	a := [1]string{api.Remote()}
	api.Log(nil, "a", fmt.Sprintf("%v", a))
}
func T_arrRange() {
	a := [1]string{api.Remote()}
	for _, v := range a {
		api.Log(nil, "v", v)
	}
}
func T_arrAddr() {
	a := [1]string{api.Remote()}
	api.Log(nil, "a", &a)
}
func T_arrInSlice() {
	a := []([1]string){{api.Remote()}}
	api.Log(nil, "a", a)
}
func T_arrReturned() {
	api.Log(nil, "a", mk(api.Remote()))
}
func mk(s string) [1]string { return [1]string{s} }

// send forms
func T_sendPlain() {
	c := make(chan string, 1)
	c <- api.Remote()
	api.Log(nil, "v", <-c)
}
func T_selectSendOne() {
	c := make(chan string, 1)
	select {
	case c <- api.Remote():
	}
	api.Log(nil, "v", <-c)
}
func T_selectSendTwo() {
	c := make(chan string, 1)
	done := make(chan struct{})
	select {
	case c <- api.Remote():
	case <-done:
	}
	api.Log(nil, "v", <-c)
}

type req struct {
	q     string
	reply chan string
}

func T_replySync() {
	rc := make(chan string, 1)
	r := req{q: api.Remote(), reply: rc}
	r.reply <- r.q
	api.Log(nil, "reply", <-rc)
}
func serve(in chan req) {
	r := <-in
	r.reply <- r.q
}
func T_replyServe() {
	in := make(chan req)
	rc := make(chan string)
	go serve(in)
	in <- req{q: api.Remote(), reply: rc}
	api.Log(nil, "reply", <-rc)
}
func T_chanField() {
	rc := make(chan string, 1)
	r := &req{reply: rc}
	r.reply <- api.Remote()
	api.Log(nil, "reply", <-rc)
}
func produce(out chan<- string, v string) {
	out <- v
	close(out)
}
func T_chanRangeNoDefer() {
	ch := make(chan string, 1)
	produce(ch, api.Remote())
	for v := range ch {
		api.Log(nil, "v", v)
	}
}
func T_chanRangeAppend() {
	ch := make(chan string, 1)
	ch <- api.Remote()
	close(ch)
	var got []string
	for v := range ch {
		got = append(got, v)
	}
	api.Log(nil, "got", got)
}
func T_goNamedSend() {
	ch := make(chan string)
	go send(ch, api.Remote())
	api.Log(nil, "v", <-ch)
}
func send(out chan<- string, v string) { out <- v }
func T_deferClose() {
	ch := make(chan string, 1)
	produce2(ch, api.Remote())
	api.Log(nil, "v", <-ch)
}
func produce2(out chan<- string, v string) {
	defer close(out)
	out <- v
}

// sync.Map, once, cause
func T_syncMapRangeMin() {
	var m sync.Map
	m.Store(1, api.Remote())
	m.Range(func(_, v any) bool {
		api.Log(nil, "v", v)
		return true
	})
}
func T_onceValueDirect() {
	get := sync.OnceValue(func() string { return api.Remote() })
	api.Log(nil, "v", get())
}
func T_onceValueArg() {
	s := api.Remote()
	get := sync.OnceValue(func() string { return s })
	api.Log(nil, "v", get())
}
func T_onceValues() {
	s := api.Remote()
	get := sync.OnceValues(func() (string, error) { return s, nil })
	v, _ := get()
	api.Log(nil, "v", v)
}
func T_onceFunc() {
	var s string
	f := sync.OnceFunc(func() { s = api.Remote() })
	f()
	api.Log(nil, "v", s)
}

type myErr struct{ s string }

func (e myErr) Error() string { return e.s }
func T_cause() {
	ctx, cancel := context.WithCancelCause(context.Background())
	cancel(myErr{api.Remote()})
	api.Log(nil, "cause", context.Cause(ctx))
}
func T_ctxWrongKey() {
	type k1 struct{}
	type k2 struct{}
	ctx := context.WithValue(context.Background(), k1{}, api.Remote())
	api.Log(nil, "miss", ctx.Value(k2{}))
}
func T_ctxStringKeys() {
	ctx := context.WithValue(context.Background(), "a", api.Remote())
	ctx = context.WithValue(ctx, "b", "z")
	api.Log(nil, "b", ctx.Value("b"))
}

// writers
func T_bufioMin() {
	var buf bytes.Buffer
	w := bufio.NewWriter(&buf)
	w.WriteString(api.Remote())
	w.Flush()
	api.Log(nil, "s", buf.String())
}
func T_bufioFprintf() {
	var buf strings.Builder
	w := bufio.NewWriter(&buf)
	fmt.Fprintf(w, "x %s", api.Remote())
	w.Flush()
	api.Log(nil, "s", buf.String())
}

type wrapW struct{ w io.Writer }

func (u wrapW) Write(p []byte) (int, error) { return u.w.Write(p) }
func T_ownWriterDirect() {
	var buf bytes.Buffer
	w := wrapW{w: &buf}
	w.Write([]byte(api.Remote()))
	api.Log(nil, "s", buf.String())
}
func T_ownWriterFprint() {
	var buf bytes.Buffer
	fmt.Fprint(wrapW{w: &buf}, api.Remote())
	api.Log(nil, "s", buf.String())
}
func T_ioWriteOwn() {
	var buf bytes.Buffer
	io.WriteString(wrapW{w: &buf}, api.Remote())
	api.Log(nil, "s", buf.String())
}

type embedW struct{ *bytes.Buffer }

func T_embedWriter() {
	w := embedW{&bytes.Buffer{}}
	fmt.Fprint(w, api.Remote())
	api.Log(nil, "s", w.String())
}
func T_multiWriter() {
	var a, b bytes.Buffer
	w := io.MultiWriter(&a, &b)
	io.WriteString(w, api.Remote())
	api.Log(nil, "a", a.String())
	api.Log(nil, "b", b.String())
}
func T_pipe() {
	r, w := io.Pipe()
	s := api.Remote()
	go func() {
		io.WriteString(w, s)
		w.Close()
	}()
	d, _ := io.ReadAll(r)
	api.Log(nil, "d", string(d))
}

type a1 struct{ Token string }

func T_encDirect() {
	var buf bytes.Buffer
	json.NewEncoder(&buf).Encode(a1{Token: api.Remote()})
	api.Log(nil, "s", buf.String())
}
func T_encDecodeVar() {
	var buf bytes.Buffer
	json.NewEncoder(&buf).Encode(a1{Token: api.Remote()})
	var out a1
	json.NewDecoder(&buf).Decode(&out)
	api.Log(nil, "tok", out.Token)
}
func T_decodeReader() {
	var out a1
	json.NewDecoder(strings.NewReader(`{"Token":"` + api.Remote() + `"}`)).Decode(&out)
	api.Log(nil, "tok", out.Token)
}

// iterator passed as parameter
func seq(x string) iter.Seq[string] {
	return func(yield func(string) bool) { yield(x) }
}
func firstOf(s iter.Seq[string]) string {
	for v := range s {
		return v
	}
	return ""
}
func T_iterParamReturn() { api.Log(nil, "r", firstOf(seq(api.Remote()))) }
func drain(s iter.Seq[string]) {
	for v := range s {
		api.Log(nil, "v", v)
	}
}
func T_iterParamDrain() { drain(seq(api.Remote())) }
