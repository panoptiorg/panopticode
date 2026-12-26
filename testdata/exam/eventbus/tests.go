package eventbus

import (
	"context"
	"errors"
	"fmt"
	"strings"
	"sync"

	"example.com/exam/api"
	"example.com/exam/eventbus/bus"
)

func TSubscribersByTopic() {
	ctx := context.Background()
	b := bus.New()
	b.Subscribe("orders", func(e bus.Event) error {
		api.Log(ctx, "order event", e.Key, e.Payload)
		return nil
	})
	b.Subscribe("users", func(e bus.Event) error {
		api.Log(ctx, "user event", e.Key)
		return nil
	})
	_ = b.Publish(bus.Event{Topic: "orders", Key: "o1", Payload: api.Remote()})
	_ = b.Publish(bus.Event{Topic: "users", Key: api.Remote()})
}

func TDeadLetters() {
	ctx := context.Background()
	b := bus.New()
	delivered := 0
	b.Subscribe("known", func(bus.Event) error { delivered++; return nil })
	_ = b.Publish(bus.Event{Topic: "known", Payload: api.Remote()})
	_ = b.Publish(bus.Event{Topic: "unknown", Payload: api.Remote()})
	api.Log(ctx, "dead", b.DeadLetters())
	api.Log(ctx, "delivered", delivered)
}

func THandlerErrorsJoined() {
	ctx := context.Background()
	b := bus.New()
	b.Subscribe("pay", func(e bus.Event) error {
		return fmt.Errorf("card %s declined", e.Meta["card"])
	})
	b.Subscribe("pay", func(e bus.Event) error { return nil })
	err := b.Publish(bus.Event{Topic: "pay", Meta: map[string]string{
		"card": api.Remote(),
	}})
	api.Log(ctx, "publish failed", err)
	err = b.Publish(bus.Event{Topic: "refund", Key: api.Remote()})
	api.Log(ctx, "refund result", err)
}

type auditor struct{ trail []string }

func (a *auditor) On(evt any) {
	switch e := evt.(type) {
	case OrderPlaced:
		a.trail = append(a.trail, "placed "+e.ID)
	case UserDeleted:
		a.trail = append(a.trail, "deleted "+e.ID+": "+e.Reason)
	}
}

type shipper struct{ labels []string }

func (s *shipper) On(evt any) {
	if o, ok := evt.(OrderPlaced); ok {
		s.labels = append(s.labels, o.Address)
	}
}

func TTypeSwitchListeners() {
	ctx := context.Background()
	a, s := &auditor{}, &shipper{}
	h := &Hub{}
	h.Add(a)
	h.Add(s)
	h.Emit(OrderPlaced{
		ID:      api.Remote(),
		Address: api.Remote(),
	})
	h.Emit(UserDeleted{
		ID:     "u7",
		Reason: api.Remote(),
	})
	api.Log(ctx, "audit trail", a.trail)
	api.Log(ctx, "labels", strings.Join(s.labels, ";"))
}

func TChainedRepublish() {
	ctx := context.Background()
	b := bus.New()
	b.Subscribe("raw", func(e bus.Event) error {
		m := e.Payload.(map[string]string)
		return b.Publish(bus.Event{Topic: "clean", Key: e.Key, Payload: m["sku"]})
	})
	b.Subscribe("clean", func(e bus.Event) error {
		api.Log(ctx, "clean event", e)
		return nil
	})
	_ = b.Publish(bus.Event{Topic: "raw", Key: "k", Payload: map[string]string{
		"sku":   api.Remote(),
		"phone": api.Remote(),
	}})
}

type hooks struct {
	before []func(context.Context, string) string
	after  []func(string)
}

func (h hooks) run(ctx context.Context, in string) string {
	for _, f := range h.before {
		in = f(ctx, in)
	}
	for _, f := range h.after {
		defer f(in)
	}
	return in
}

func TBeforeHooksTransform() {
	ctx := context.Background()
	h := hooks{
		before: []func(context.Context, string) string{
			func(ctx context.Context, s string) string {
				api.Log(ctx, "raw input", s)
				return "***"
			},
			func(_ context.Context, s string) string { return "masked:" + s },
		},
		after: []func(string){func(s string) { api.Log(ctx, "after", s) }},
	}
	out := h.run(ctx, api.Remote())
	api.Log(ctx, "result", out)
}

func TAsyncConsumer() {
	ctx := context.Background()
	events := make(chan bus.Event)
	results := make(chan string, 4)
	var wg sync.WaitGroup
	wg.Add(1)
	go func() {
		defer wg.Done()
		for e := range events {
			results <- e.Meta["trace"]
		}
		close(results)
	}()
	events <- bus.Event{Meta: map[string]string{
		"trace": api.Remote(),
		"auth":  api.Remote(),
	}}
	close(events)
	wg.Wait()
	for r := range results {
		api.Log(ctx, "trace", r)
	}
	api.Log(ctx, "done", len(events))
}

type outbox struct {
	pending []bus.Event
}

func (o *outbox) add(e bus.Event) { o.pending = append(o.pending, e) }

func (o *outbox) flush(send func(bus.Event) error) (failed []bus.Event) {
	for _, e := range o.pending {
		if err := send(e); err != nil {
			failed = append(failed, e)
		}
	}
	o.pending = nil
	return failed
}

func TOutboxFlush() {
	ctx := context.Background()
	var o outbox
	o.add(bus.Event{Topic: "ok", Payload: api.Remote()})
	o.add(bus.Event{Topic: "bad", Payload: api.Remote()})
	failed := o.flush(func(e bus.Event) error {
		if e.Topic == "bad" {
			return errors.New("broker refused")
		}
		return nil
	})
	for _, e := range failed {
		api.Log(ctx, "retry later", e.Topic, e.Payload)
	}
	api.Log(ctx, "pending", o.pending)
}

type once struct {
	seen map[string]bool
	next bus.Handler
}

func (o *once) handle(e bus.Event) error {
	if o.seen[e.Key] {
		return fmt.Errorf("duplicate %s", e.Key)
	}
	o.seen[e.Key] = true
	return o.next(e)
}

func TDedupMethodValue() {
	ctx := context.Background()
	b := bus.New()
	d := &once{seen: map[string]bool{}, next: func(e bus.Event) error {
		api.Log(ctx, "processing", e.Payload)
		return nil
	}}
	b.Subscribe("t", d.handle)
	_ = b.Publish(bus.Event{Topic: "t", Key: "same", Payload: api.Remote()})
	err := b.Publish(bus.Event{Topic: "t", Key: "same", Payload: api.Remote()})
	api.Log(ctx, "second publish", err)
}
