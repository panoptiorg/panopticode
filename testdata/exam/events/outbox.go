package events

import (
	"context"
	"sync"

	"example.com/exam/api"
	"example.com/exam/events/bus"
)

type record struct {
	seq   int
	event bus.Event
}

type outbox struct {
	queue []record
	next  int
}

func (o *outbox) add(e bus.Event) {
	o.next++
	o.queue = append(o.queue, record{seq: o.next, event: e})
}

func (o *outbox) pop() (bus.Event, bool) {
	if len(o.queue) == 0 {
		return nil, false
	}
	r := o.queue[0]
	o.queue = o.queue[1:]
	return r.event, true
}

// TOutboxOrder drains events in the order of arrival.
func TOutboxOrder() {
	o := &outbox{}
	o.add(bus.OrderCancelled{ID: "1", Reason: api.Remote()})
	o.add(bus.OrderCancelled{ID: "2", Reason: api.Remote()})
	first, _ := o.pop()
	api.Log(context.Background(), "first", first)
	second, _ := o.pop()
	api.Log(context.Background(), "second", second)
}

// TItemsCopy takes a copy of the items before the producer changes them.
func TItemsCopy() {
	items := []string{api.Remote(), "socks"}
	shared := bus.OrderPlaced{Items: items}
	frozen := bus.OrderPlaced{Items: append([]string(nil), items...)}
	items[1] = api.Remote()
	api.Log(context.Background(), "shared second", shared.Items[1])
	api.Log(context.Background(), "frozen", frozen.Items)
}

// TConsumerGroup lets two workers write their own results.
func TConsumerGroup() {
	jobs := map[string]bus.OrderPlaced{
		"a": {ID: "a", Buyer: api.Remote()},
		"b": {ID: "b", Address: api.Remote()},
	}
	var mu sync.Mutex
	var wg sync.WaitGroup
	buyers := map[string]string{}
	for key, job := range jobs {
		wg.Add(1)
		go func(k string, p bus.OrderPlaced) {
			defer wg.Done()
			mu.Lock()
			defer mu.Unlock()
			buyers[k] = p.Buyer
		}(key, job)
	}
	wg.Wait()
	api.Log(context.Background(), "buyer a", buyers["a"])
	api.Log(context.Background(), "buyer b", buyers["b"])
}

// TLastReason keeps only the latest reason per order.
func TLastReason() {
	history := []bus.OrderCancelled{
		{ID: "7", Reason: api.Remote()},
		{ID: "8", Reason: api.Remote()},
		{ID: "7", Reason: "duplicate"},
	}
	latest := map[string]string{}
	for _, e := range history {
		latest[e.ID] = e.Reason
	}
	api.Log(context.Background(), "order 7", latest["7"])
	api.Log(context.Background(), "order 8", latest["8"])
}
