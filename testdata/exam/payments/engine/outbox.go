package engine

import "sync"

type Event struct {
	Topic string
	Key   string
	Body  string
}

// Outbox delivers events from one worker goroutine.
type Outbox struct {
	in   chan Event
	wg   sync.WaitGroup
	sent []Event
}

func NewOutbox() *Outbox {
	o := &Outbox{in: make(chan Event, 16)}
	o.wg.Add(1)
	go func() {
		defer o.wg.Done()
		for e := range o.in {
			o.sent = append(o.sent, e)
		}
	}()
	return o
}

func (o *Outbox) Put(e Event) { o.in <- e }

// Close stops the worker and returns everything it delivered.
func (o *Outbox) Close() []Event {
	close(o.in)
	o.wg.Wait()
	return o.sent
}
