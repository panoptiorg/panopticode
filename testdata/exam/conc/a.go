package conc

import (
	"context"
	"sort"
	"sync"
	"sync/atomic"
	"time"

	"example.com/exam/api"
)

func T_chanBuffered() {
	a, b := make(chan string, 1), make(chan string, 1)
	a <- api.Remote()
	b <- "clean"
	api.Log(nil, "a", <-a)
	api.Log(nil, "b", <-b)
}

func T_chanGoroutine() {
	ch := make(chan string)
	go func() { ch <- api.Remote() }()
	api.Log(nil, "v", <-ch)
}

func produce(out chan<- string, v string) {
	defer close(out)
	out <- v
}

func T_chanRange() {
	ch := make(chan string)
	go produce(ch, api.Remote())
	var got []string
	for v := range ch {
		got = append(got, v)
	}
	api.Log(nil, "got", got)
}

type job struct{ id, body string }

func worker(in <-chan job, out chan<- string, wg *sync.WaitGroup) {
	defer wg.Done()
	for j := range in {
		out <- j.id
	}
}

func T_workerPool() {
	in, out := make(chan job, 1), make(chan string, 1)
	var wg sync.WaitGroup
	wg.Add(1)
	go worker(in, out, &wg)
	in <- job{id: "j1", body: api.Remote()}
	close(in)
	wg.Wait()
	api.Log(nil, "out", <-out)
}

func T_waitGroupResults() {
	var wg sync.WaitGroup
	res := make([]string, 2)
	for i, s := range []string{api.Remote(), "b"} {
		wg.Add(1)
		go func(i int, s string) {
			defer wg.Done()
			res[i] = s
		}(i, s)
	}
	wg.Wait()
	api.Log(nil, "res", res)
}

func T_wgGo() {
	var wg sync.WaitGroup
	var a, b string
	wg.Go(func() { a = api.Remote() })
	wg.Go(func() { b = "clean" })
	wg.Wait()
	api.Log(nil, "a", a)
	api.Log(nil, "b", b)
}

func T_mutexAppend() {
	var mu sync.Mutex
	var wg sync.WaitGroup
	m := map[string]string{}
	wg.Add(1)
	go func() {
		defer wg.Done()
		mu.Lock()
		m["k"] = api.Remote()
		mu.Unlock()
	}()
	wg.Wait()
	api.Log(nil, "m", m)
}

func T_select() {
	a, b := make(chan string, 1), make(chan string, 1)
	a <- api.Remote()
	select {
	case v := <-a:
		api.Log(nil, "a", v)
	case v := <-b:
		api.Log(nil, "b", v)
	}
}

func T_selectSend() {
	a := make(chan string, 1)
	select {
	case a <- api.Remote():
	default:
	}
	api.Log(nil, "a", <-a)
}

func T_selectTimeout() {
	res := make(chan string, 1)
	errc := make(chan string, 1)
	go func() { res <- api.Remote() }()
	ctx := context.Background()
	select {
	case v := <-res:
		api.Log(nil, "res", v)
	case e := <-errc:
		api.Log(nil, "err", e)
	case <-ctx.Done():
	case <-time.After(time.Hour):
	}
}

type group struct {
	wg   sync.WaitGroup
	once sync.Once
	err  error
}

func (g *group) Go(f func() error) {
	g.wg.Add(1)
	go func() {
		defer g.wg.Done()
		if err := f(); err != nil {
			g.once.Do(func() { g.err = err })
		}
	}()
}

func (g *group) Wait() error { g.wg.Wait(); return g.err }

type strErr struct{ s string }

func (e strErr) Error() string { return e.s }

func T_errgroup() {
	var g group
	var name string
	g.Go(func() error {
		name = "bob"
		return nil
	})
	g.Go(func() error { return strErr{api.Remote()} })
	err := g.Wait()
	api.Log(nil, "name", name)
	api.Log(nil, "err", err)
}

type future struct {
	done chan struct{}
	val  string
}

func async(f func() string) *future {
	fu := &future{done: make(chan struct{})}
	go func() {
		fu.val = f()
		close(fu.done)
	}()
	return fu
}

func (f *future) Get() string { <-f.done; return f.val }

func T_future() {
	a := async(func() string { return api.Remote() })
	b := async(func() string { return "clean" })
	api.Log(nil, "a", a.Get())
	api.Log(nil, "b", b.Get())
}

type req struct {
	q     string
	reply chan string
}

func T_replyChan() {
	in := make(chan req)
	go func() {
		for r := range in {
			r.reply <- "re:" + r.q
		}
	}()
	rc := make(chan string)
	in <- req{q: api.Remote(), reply: rc}
	api.Log(nil, "reply", <-rc)
	close(in)
}

func stage(in <-chan string) <-chan string {
	out := make(chan string)
	go func() {
		defer close(out)
		for v := range in {
			out <- "s(" + v + ")"
		}
	}()
	return out
}

func T_pipeline() {
	src := make(chan string, 1)
	src <- api.Remote()
	close(src)
	for v := range stage(stage(src)) {
		api.Log(nil, "v", v)
	}
}

func T_fanIn() {
	out := make(chan string, 2)
	var wg sync.WaitGroup
	for _, s := range []string{api.Remote(), "z"} {
		wg.Add(1)
		go func() {
			defer wg.Done()
			out <- s
		}()
	}
	wg.Wait()
	close(out)
	var all []string
	for v := range out {
		all = append(all, v)
	}
	sort.Strings(all)
	api.Log(nil, "all", all)
}

func T_semaphore() {
	sem := make(chan struct{}, 1)
	v := api.Remote()
	sem <- struct{}{}
	<-sem
	api.Log(nil, "n", len(sem))
	api.Log(nil, "v", v)
}

func T_chanOfChan() {
	cc := make(chan chan string, 1)
	c := make(chan string, 1)
	cc <- c
	(<-cc) <- api.Remote()
	api.Log(nil, "v", <-c)
}

func T_syncMap() {
	var m sync.Map
	m.Store("a", api.Remote())
	v, _ := m.Load("a")
	api.Log(nil, "a", v)
}

func T_syncMapRange() {
	var m sync.Map
	m.Store("a", api.Remote())
	m.Range(func(k, v any) bool {
		api.Log(nil, "k", k)
		api.Log(nil, "v", v)
		return true
	})
}

func T_syncMapLoadOrStore() {
	var m sync.Map
	m.Store("a", api.Remote())
	act, loaded := m.LoadOrStore("a", "other")
	api.Log(nil, "act", act, loaded)
}

func T_atomicValue() {
	var v atomic.Value
	v.Store(api.Remote())
	s, _ := v.Load().(string)
	api.Log(nil, "s", s)
}

type conf struct{ key string }

func T_atomicPointer() {
	var p atomic.Pointer[conf]
	p.Store(&conf{key: api.Remote()})
	api.Log(nil, "key", p.Load().key)
}

func T_syncPool() {
	pool := sync.Pool{New: func() any { return &conf{key: api.Remote()} }}
	c := pool.Get().(*conf)
	api.Log(nil, "key", c.key)
}

type ctxKey int

const (
	userKey ctxKey = iota
	traceKey
)

func T_contextValues() {
	ctx := context.WithValue(context.Background(), userKey, api.Remote())
	ctx = context.WithValue(ctx, traceKey, "trace")
	api.Log(nil, "user", ctx.Value(userKey))
	api.Log(nil, "trace", ctx.Value(traceKey))
}

type ctxA struct{}
type ctxB struct{}

func withUser(ctx context.Context, u string) context.Context {
	return context.WithValue(ctx, ctxA{}, u)
}

func userFrom(ctx context.Context) string {
	u, _ := ctx.Value(ctxA{}).(string)
	return u
}

func T_contextHelpers() {
	ctx := withUser(context.Background(), api.Remote())
	ctx2 := context.WithValue(ctx, ctxB{}, "b")
	ctx3, cancel := context.WithCancel(ctx2)
	defer cancel()
	api.Log(nil, "u", userFrom(ctx3))
	api.Log(nil, "b", ctx3.Value(ctxB{}))
}

func T_contextCause() {
	ctx, cancel := context.WithCancelCause(context.Background())
	cancel(strErr{api.Remote()})
	api.Log(nil, "err", ctx.Err())
	api.Log(nil, "cause", context.Cause(ctx))
}

func T_afterFunc() {
	done := make(chan struct{})
	var v string
	time.AfterFunc(0, func() { v = api.Remote(); close(done) })
	<-done
	api.Log(nil, "v", v)
}
