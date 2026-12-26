// Package idem makes retried operations safe to repeat.
package idem

import (
	"container/list"
	"context"
	"fmt"
	"strings"
	"sync"

	"example.com/exam/api"
	"example.com/exam/idem/key"
	"example.com/exam/idem/store"
)

type response struct {
	Body   string
	Status int
}

func TReplayReturnsFirstAnswer() {
	ctx := context.Background()
	s := store.New[string, response]()
	first, _ := s.Do("k1", func() response { return response{Body: api.Remote(), Status: 200} })
	again, replayed := s.Do("k1", func() response { return response{Body: api.Remote(), Status: 200} })
	other, _ := s.Do("k2", func() response { return response{Body: "created", Status: 201} })
	api.Log(ctx, "first", "resp", first)
	api.Log(ctx, "again", "resp", again, "replayed", replayed)
	api.Log(ctx, "other", "resp", other)
}

func TKeyParts() {
	ctx := context.Background()
	p := key.Parts{
		Tenant:    "acme",
		Operation: api.Remote(),
		Reference: api.Remote(),
		Attempt:   2,
	}
	api.Log(ctx, "full", "key", p.Full())
	api.Log(ctx, "stable", "key", p.Stable())
	p.Operation = "payout"
	api.Log(ctx, "replaced", "key", p.Stable())
}

func TBuilderChain() {
	ctx := context.Background()
	user := api.Remote()
	cart := api.Remote()
	b := &key.Builder{}
	b.Add("order").Add(user)
	k := b.String()
	other := new(key.Builder).Add("cart").Add("anonymous").String()
	mixed := new(key.Builder).Add("cart").Add(strings.TrimSpace("  " + cart + "  ")).String()
	api.Log(ctx, "order key", "key", k)
	api.Log(ctx, "guest key", "key", other)
	api.Log(ctx, "cart key", "key", mixed)
}

type outboxItem struct {
	Key  string
	Body string
}

type outbox struct {
	mu      sync.Mutex
	pending *list.List
	sent    []outboxItem
}

func (o *outbox) add(it outboxItem) {
	o.mu.Lock()
	defer o.mu.Unlock()
	o.pending.PushBack(it)
}

func (o *outbox) flush(publish func(outboxItem) bool) {
	o.mu.Lock()
	defer o.mu.Unlock()
	var next *list.Element
	for e := o.pending.Front(); e != nil; e = next {
		next = e.Next()
		it := e.Value.(outboxItem)
		if publish(it) {
			o.sent = append(o.sent, it)
			o.pending.Remove(e)
		}
	}
}

func TOutboxFlush() {
	ctx := context.Background()
	o := &outbox{pending: list.New()}
	o.add(outboxItem{Key: "a", Body: api.Remote()})
	o.add(outboxItem{Key: "b", Body: api.Remote()})
	o.flush(func(it outboxItem) bool { return it.Key == "a" })
	api.Log(ctx, "sent", "items", o.sent)
	left := o.pending.Front().Value.(outboxItem)
	api.Log(ctx, "pending", "item", left)
	api.Log(ctx, "pending", "count", o.pending.Len())
}

type ref struct {
	Order string
	Line  int
}

func TStructKeys() {
	ctx := context.Background()
	s := store.New[ref, string]()
	s.Put(ref{Order: "o1", Line: 1}, api.Remote())
	s.Put(ref{Order: "o1", Line: 2}, "cached")
	s.Put(ref{Order: api.Remote(), Line: 3}, "cached")
	a, _ := s.Get(ref{Order: "o1", Line: 1})
	b, _ := s.Get(ref{Order: "o1", Line: 2})
	_, found := s.Get(ref{Order: "o1", Line: 3})
	api.Log(ctx, "line one", "value", a)
	api.Log(ctx, "line two", "value", b)
	api.Log(ctx, "line three", "found", found)
}

type operation interface {
	Key() string
	Describe() string
}

type transfer struct {
	From, To string
}

func (t transfer) Key() string      { return "transfer:" + t.From }
func (t transfer) Describe() string { return fmt.Sprintf("%s -> %s", t.From, t.To) }

type ping struct{ note string }

func (p ping) Key() string      { return "ping" }
func (p ping) Describe() string { return "ping " + p.note }

func TOperationJournal() {
	ctx := context.Background()
	ops := []operation{
		transfer{
			From: api.Remote(),
			To:   api.Remote(),
		},
		ping{note: api.Remote()},
	}
	journal := map[string]string{}
	for _, op := range ops {
		journal[op.Key()] = op.Describe()
	}
	api.Log(ctx, "ping entry", "text", journal["ping"])
	for _, op := range ops[:1] {
		api.Log(ctx, "transfer key", "key", op.Key())
	}
	api.Log(ctx, "ping key", "key", ops[1].Key())
}

type attempts struct {
	errors []string
	max    int
}

func (a *attempts) run(op func(n int) (string, error)) (string, bool) {
	for n := 1; n <= a.max; n++ {
		out, err := op(n)
		if err != nil {
			a.errors = append(a.errors, err.Error())
			continue
		}
		return out, true
	}
	return "", false
}

func TRetryWithSameKey() {
	ctx := context.Background()
	idempotencyKey := api.Remote()
	busy := api.Remote()
	receipt := api.Remote()
	var headers []map[string]string
	a := &attempts{max: 3}
	out, ok := a.run(func(n int) (string, error) {
		headers = append(headers, map[string]string{"Idempotency-Key": idempotencyKey})
		if n < 2 {
			return "", fmt.Errorf("busy: %s", busy)
		}
		return receipt, nil
	})
	api.Log(ctx, "headers", "sent", headers)
	api.Log(ctx, "failures", "list", a.errors)
	api.Log(ctx, "result", "receipt", out, "ok", ok)
}

type cache struct {
	values map[string]string
}

func (c *cache) forget(k string) { delete(c.values, k) }

func (c *cache) overwrite(k, v string) { c.values[k] = v }

func TForgetAndOverwrite() {
	ctx := context.Background()
	c := &cache{values: map[string]string{}}
	old := api.Remote()
	fresh := api.Remote()
	kept := api.Remote()
	c.overwrite("x", old)
	c.overwrite("y", kept)
	c.overwrite("z", old)
	c.overwrite("x", fresh)
	c.forget("z")
	api.Log(ctx, "x", "value", c.values["x"])
	api.Log(ctx, "y", "value", c.values["y"])
	api.Log(ctx, "z", "value", c.values["z"])
	api.Log(ctx, "cache", "all", c.values)
}
