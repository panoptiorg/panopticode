package pool

import (
	"errors"
	"fmt"
	"strings"
	"sync"

	"example.com/exam/api"
)

type job struct {
	id   int
	name string
}

type result struct {
	id  int
	out string
}

func worker(jobs <-chan job, results chan<- result, wg *sync.WaitGroup) {
	defer wg.Done()
	for j := range jobs {
		results <- result{id: j.id, out: "done " + j.name}
	}
}

func TResultsByIndex() {
	names := []string{api.Remote(), "static-job",
		api.Remote()}
	jobs := make(chan job, len(names))
	results := make(chan result, len(names))
	var wg sync.WaitGroup
	for range 3 {
		wg.Add(1)
		go worker(jobs, results, &wg)
	}
	for i, n := range names {
		jobs <- job{id: i, name: n}
	}
	close(jobs)
	wg.Wait()
	close(results)
	out := make([]string, len(names))
	for r := range results {
		out[r.id] = r.out
	}
	api.Log(nil, "first", out[0])
	api.Log(nil, "second", out[1])
}

type collector struct {
	mu     sync.Mutex
	ok     []string
	failed map[string]error
}

func (c *collector) success(s string) {
	c.mu.Lock()
	defer c.mu.Unlock()
	c.ok = append(c.ok, s)
}

func (c *collector) fail(k string, err error) {
	c.mu.Lock()
	defer c.mu.Unlock()
	c.failed[k] = err
}

func TMutexCollector() {
	c := &collector{failed: map[string]error{}}
	inputs := map[string]string{"good": api.Remote(),
		"bad": api.Remote()}
	var wg sync.WaitGroup
	for k, v := range inputs {
		wg.Add(1)
		go func() {
			defer wg.Done()
			if k == "bad" {
				c.fail(k, fmt.Errorf("cannot process %q", v))
				return
			}
			c.success(v)
		}()
	}
	wg.Wait()
	api.Log(nil, "succeeded", c.ok)
	api.Log(nil, "failure", c.failed["bad"])
}

func stage(in <-chan string, f func(string) string) <-chan string {
	out := make(chan string)
	go func() {
		defer close(out)
		for v := range in {
			out <- f(v)
		}
	}()
	return out
}

func emit(values ...string) <-chan string {
	out := make(chan string, len(values))
	for _, v := range values {
		out <- v
	}
	close(out)
	return out
}

func mask(string) string { return "******" }

func TChannelStages() {
	names := stage(emit(api.Remote()), strings.TrimSpace)
	upper := stage(names, strings.ToUpper)
	secrets := stage(emit(api.Remote()), mask)
	for v := range upper {
		api.Log(nil, "name stage", v)
	}
	for v := range secrets {
		api.Log(nil, "secret stage", v)
	}
}

type task struct {
	payload string
	reply   chan string
}

func serve(tasks <-chan task, quit <-chan struct{}, done chan<- int) {
	n := 0
	for {
		select {
		case t := <-tasks:
			n++
			t.reply <- "ack:" + t.payload
		case <-quit:
			done <- n
			return
		}
	}
}

func TRequestReply() {
	tasks := make(chan task)
	quit := make(chan struct{})
	done := make(chan int)
	go serve(tasks, quit, done)
	a := task{payload: api.Remote(), reply: make(chan string, 1)}
	b := task{payload: api.Remote(), reply: make(chan string, 1)}
	tasks <- a
	tasks <- b
	first := <-a.reply
	<-b.reply
	close(quit)
	api.Log(nil, "reply a", first)
	api.Log(nil, "served", <-done)
}

func parallel[T, R any](items []T, f func(T) R) []R {
	out := make([]R, len(items))
	var wg sync.WaitGroup
	for i, it := range items {
		wg.Add(1)
		go func(i int, it T) {
			defer wg.Done()
			out[i] = f(it)
		}(i, it)
	}
	wg.Wait()
	return out
}

type account struct {
	Login string
	Token string
}

type public struct {
	Login string
	Token string
}

func TGenericParallelMap() {
	accounts := []account{
		{Login: api.Remote(),
			Token: api.Remote()},
		{Login: "system", Token: api.Remote()},
	}
	views := parallel(accounts, func(a account) public {
		return public{Login: a.Login, Token: "hidden"}
	})
	api.Log(nil, "views", views)
	tokens := parallel(accounts, func(a account) string { return a.Token })
	api.Log(nil, "system token", tokens[1])
}

var errEmpty = errors.New("empty input")

type firstError struct {
	once sync.Once
	err  error
}

func (f *firstError) set(err error) { f.once.Do(func() { f.err = err }) }

func validate(field, value string) error {
	if value == "" {
		return errEmpty
	}
	if field == "iban" {
		return fmt.Errorf("field %s: unsupported value %s", field, value)
	}
	return nil
}

func TGroupFirstError() {
	fields := []struct{ name, value string }{
		{"iban", api.Remote()},
		{"comment", api.Remote()},
	}
	var fe firstError
	var wg sync.WaitGroup
	for _, f := range fields {
		wg.Add(1)
		go func() {
			defer wg.Done()
			if err := validate(f.name, f.value); err != nil {
				fe.set(err)
			}
		}()
	}
	wg.Wait()
	api.Log(nil, "first error", fe.err)
	api.Log(nil, "empty sentinel", errEmpty)
}

type limiter struct {
	slots chan struct{}
	wg    sync.WaitGroup
}

func (l *limiter) run(f func()) {
	l.wg.Add(1)
	l.slots <- struct{}{}
	go func() {
		defer l.wg.Done()
		defer func() { <-l.slots }()
		f()
	}()
}

func TSemaphoreLimiter() {
	l := &limiter{slots: make(chan struct{}, 2)}
	var uploaded, skipped string
	name := api.Remote()
	draft := api.Remote()
	isDraft := true
	l.run(func() { uploaded = "uploads/" + name })
	l.run(func() {
		if isDraft {
			skipped = "draft skipped"
			return
		}
		skipped = draft
	})
	l.wg.Wait()
	api.Log(nil, "uploaded", uploaded)
	api.Log(nil, "skipped", skipped)
}

func shardOf(region string) int {
	if region == "north" {
		return 0
	}
	return 1
}

func TShardedWorkers() {
	shards := [2]chan string{make(chan string, 4), make(chan string, 4)}
	north := api.Remote()
	south := api.Remote()
	shards[shardOf("north")] <- north
	shards[shardOf("south")] <- south
	var seen [2][]string
	var wg sync.WaitGroup
	for i, ch := range shards {
		close(ch)
		wg.Add(1)
		go func() {
			defer wg.Done()
			for v := range ch {
				seen[i] = append(seen[i], v)
			}
		}()
	}
	wg.Wait()
	api.Log(nil, "shard zero", seen[0])
	api.Log(nil, "shard one", seen[1])
}

type stats struct {
	sync.Mutex
	count int
	last  string
}

func (s *stats) observe(v string) {
	s.Lock()
	s.count++
	s.last = v
	s.Unlock()
}

func TEmbeddedMutexStats() {
	var reads, writes stats
	var wg sync.WaitGroup
	q := api.Remote()
	doc := api.Remote()
	wg.Add(2)
	go func() { defer wg.Done(); reads.observe(q) }()
	go func() { defer wg.Done(); writes.observe(doc) }()
	wg.Wait()
	api.Log(nil, "last read", reads.last)
	api.Log(nil, "writes", writes.count)
}
