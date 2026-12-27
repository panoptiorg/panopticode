package wp

import (
	"context"
	"fmt"
	"strings"
	"sync"

	"example.com/exam/api"
)

type job struct{ ID, Payload, Owner string }
type result struct {
	ID, Out string
	Err     error
}

func worker(wg *sync.WaitGroup, in <-chan job, out chan<- result) {
	defer wg.Done()
	for j := range in {
		out <- result{ID: j.ID, Out: "done " + j.Payload}
	}
}

func TWorkerPool() {
	in := make(chan job, 4)
	out := make(chan result, 4)
	var wg sync.WaitGroup
	for i := 0; i < 3; i++ {
		wg.Add(1)
		go worker(&wg, in, out)
	}
	in <- job{
		ID:      "1",
		Payload: api.Remote(),
		Owner:   api.Remote(),
	}
	close(in)
	wg.Wait()
	close(out)
	for r := range out {
		api.Log(nil, "out", r.Out)
		api.Log(nil, "id", r.ID)
	}
}

func TFanOutIndex() {
	ids := []string{api.Remote(), "b"}
	out := make([]result, len(ids))
	var wg sync.WaitGroup
	for i, id := range ids {
		wg.Add(1)
		go func() {
			defer wg.Done()
			out[i] = result{ID: id, Err: fmt.Errorf("fail %s", id)}
		}()
	}
	wg.Wait()
	for _, r := range out {
		api.Log(nil, "err", r.Err)
	}
}

type pool struct {
	tasks chan func()
	done  chan struct{}
}

func newPool() *pool {
	p := &pool{tasks: make(chan func(), 8), done: make(chan struct{})}
	go func() {
		for t := range p.tasks {
			t()
		}
		close(p.done)
	}()
	return p
}
func (p *pool) Submit(f func()) { p.tasks <- f }
func (p *pool) Close()          { close(p.tasks); <-p.done }

func TTaskPool() {
	p := newPool()
	v := api.Remote()
	p.Submit(func() { api.Log(nil, "task", v) })
	p.Close()
}

type errGroup struct {
	wg   sync.WaitGroup
	once sync.Once
	err  error
}

func (g *errGroup) Go(f func() error) {
	g.wg.Add(1)
	go func() {
		defer g.wg.Done()
		if err := f(); err != nil {
			g.once.Do(func() { g.err = err })
		}
	}()
}
func (g *errGroup) Wait() error { g.wg.Wait(); return g.err }

func TErrGroup() {
	var g errGroup
	var a, b string
	g.Go(func() error { a = api.Remote(); return nil })
	g.Go(func() error { b = "x"; return fmt.Errorf("bad %s", api.Remote()) })
	err := g.Wait()
	api.Log(nil, "a", a)
	api.Log(nil, "b", b)
	api.Log(nil, "err", err)
}

type Batcher struct {
	size  int
	buf   []string
	flush func([]string)
}

func (b *Batcher) Add(s string) {
	b.buf = append(b.buf, s)
	if len(b.buf) >= b.size {
		b.Flush()
	}
}
func (b *Batcher) Flush() {
	if len(b.buf) == 0 {
		return
	}
	b.flush(b.buf)
	b.buf = nil
}

func TBatcher() {
	b := &Batcher{size: 2, flush: func(x []string) { api.Log(nil, "batch", strings.Join(x, ",")) }}
	b.Add(api.Remote())
	b.Add("two")
	b.Add(api.Remote())
	b.Flush()
}

func TBatchReset() {
	buf := []string{api.Remote()}
	buf = buf[:0]
	buf = append(buf, "fresh")
	api.Log(nil, "buf", buf)
}

func chunks(s []string, n int) [][]string {
	var out [][]string
	for n < len(s) {
		s, out = s[n:], append(out, s[:n])
	}
	return append(out, s)
}

func TChunks() {
	for _, c := range chunks([]string{api.Remote(), "b", "c"}, 2) {
		api.Log(nil, "chunk", c)
	}
}

type Event interface{ Topic() string }
type UserCreated struct{ Name, Email string }
type OrderPaid struct{ Card, Amount string }

func (UserCreated) Topic() string { return "user" }
func (OrderPaid) Topic() string   { return "order" }

type Bus struct{ subs map[string][]func(Event) }

func NewBus() *Bus { return &Bus{subs: map[string][]func(Event){}} }
func (b *Bus) Sub(t string, f func(Event)) {
	b.subs[t] = append(b.subs[t], f)
}
func (b *Bus) Pub(e Event) {
	for _, f := range b.subs[e.Topic()] {
		f(e)
	}
}

func TBusTopics() {
	b := NewBus()
	b.Sub("user", func(e Event) { api.Log(nil, "user", e.(UserCreated).Name) })
	b.Sub("order", func(e Event) { api.Log(nil, "order", e.(OrderPaid).Amount) })
	b.Pub(UserCreated{
		Name:  api.Remote(),
		Email: api.Remote(),
	})
	b.Pub(OrderPaid{
		Card:   api.Remote(),
		Amount: api.Remote(),
	})
}

func TBusNoSub() {
	b := NewBus()
	b.Sub("order", func(e Event) { api.Log(nil, "order", e) })
	b.Pub(UserCreated{Name: api.Remote()})
}

func On[T Event](b *Bus, f func(T)) {
	var zero T
	b.Sub(zero.Topic(), func(e Event) {
		if t, ok := e.(T); ok {
			f(t)
		}
	})
}

func TBusTyped() {
	b := NewBus()
	On(b, func(u UserCreated) { api.Log(nil, "u", u.Email) })
	On(b, func(o OrderPaid) { api.Log(nil, "o", o.Card) })
	b.Pub(UserCreated{
		Name:  api.Remote(),
		Email: api.Remote(),
	})
}

type msg struct {
	topic string
	body  []byte
}

func TTopicChannels() {
	chans := map[string]chan msg{"a": make(chan msg, 1), "b": make(chan msg, 1)}
	chans["a"] <- msg{"a", []byte(api.Remote())}
	chans["b"] <- msg{"b", []byte(api.Remote())}
	m := <-chans["a"]
	api.Log(nil, "a", string(m.body))
}

func TTwoChannels() {
	users := make(chan string, 1)
	secrets := make(chan string, 1)
	users <- api.Remote()
	secrets <- api.Remote()
	api.Log(nil, "u", <-users)
}

func TSelectStop() {
	data := make(chan string)
	stop := make(chan struct{})
	res := make(chan string, 1)
	go func() {
		var acc []string
		for {
			select {
			case s := <-data:
				acc = append(acc, s)
			case <-stop:
				res <- strings.Join(acc, "+")
				return
			}
		}
	}()
	data <- api.Remote()
	data <- "k"
	close(stop)
	api.Log(nil, "res", <-res)
}

func stage(in <-chan string, f func(string) string) <-chan string {
	out := make(chan string)
	go func() {
		defer close(out)
		for s := range in {
			out <- f(s)
		}
	}()
	return out
}
func source(vs ...string) <-chan string {
	c := make(chan string, len(vs))
	for _, v := range vs {
		c <- v
	}
	close(c)
	return c
}

func TChannelPipeline() {
	a := stage(source(api.Remote()), strings.TrimSpace)
	b := stage(source(api.Remote()), func(s string) string { return fmt.Sprint(len(s)) })
	for s := range a {
		api.Log(nil, "a", s)
	}
	for s := range b {
		api.Log(nil, "b", s)
	}
}

type req struct {
	in    string
	reply chan string
}

func TRequestReply() {
	q := make(chan req)
	go func() {
		for r := range q {
			r.reply <- "echo " + r.in
		}
	}()
	r1 := req{api.Remote(), make(chan string, 1)}
	r2 := req{"static", make(chan string, 1)}
	q <- r1
	q <- r2
	api.Log(nil, "r1", <-r1.reply)
	api.Log(nil, "r2", <-r2.reply)
}

type Outbox struct {
	mu      sync.Mutex
	pending []Event
}

func (o *Outbox) Add(e ...Event) {
	o.mu.Lock()
	defer o.mu.Unlock()
	o.pending = append(o.pending, e...)
}
func (o *Outbox) Drain() (out []Event) {
	out, o.pending = o.pending, nil
	return out
}

func TOutbox() {
	var o Outbox
	o.Add(UserCreated{Name: api.Remote()})
	first := o.Drain()
	o.Add(OrderPaid{Card: api.Remote()})
	second := o.Drain()
	api.Log(nil, "first", first)
	api.Log(nil, "second", second)
}

func TSemaphore() {
	sem := make(chan struct{}, 2)
	var mu sync.Mutex
	var wg sync.WaitGroup
	seen := map[string]string{}
	for _, k := range []string{"a", "b"} {
		wg.Add(1)
		sem <- struct{}{}
		go func(key string) {
			defer func() { <-sem; wg.Done() }()
			mu.Lock()
			seen[key] = api.Remote()
			mu.Unlock()
		}(k)
	}
	wg.Wait()
	api.Log(nil, "seen", seen)
}

func process(ctx context.Context, items []job, f func(context.Context, job) error) (failed []string) {
	for _, it := range items {
		if err := f(ctx, it); err != nil {
			failed = append(failed, it.ID)
		}
	}
	return
}

func TFailedIDs() {
	items := []job{{
		ID:      api.Remote(),
		Payload: api.Remote(),
	}}
	failed := process(context.Background(), items, func(_ context.Context, j job) error {
		return fmt.Errorf("x")
	})
	api.Log(nil, "failed", failed)
}
