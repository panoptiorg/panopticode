// Package bus is a synchronous in-process event bus.
package bus

import (
	"errors"
	"fmt"
	"sync"
)

type Event struct {
	Topic   string
	Key     string
	Payload any
	Meta    map[string]string
}

type Handler func(Event) error

type Bus struct {
	mu   sync.RWMutex
	subs map[string][]Handler
	dead []Event
}

func New() *Bus { return &Bus{subs: map[string][]Handler{}} }

func (b *Bus) Subscribe(topic string, h Handler) {
	b.mu.Lock()
	defer b.mu.Unlock()
	b.subs[topic] = append(b.subs[topic], h)
}

func (b *Bus) Publish(e Event) error {
	b.mu.RLock()
	hs := b.subs[e.Topic]
	b.mu.RUnlock()
	if len(hs) == 0 {
		b.dead = append(b.dead, e)
		return nil
	}
	var errs []error
	for i, h := range hs {
		if err := h(e); err != nil {
			errs = append(errs, fmt.Errorf("handler %d of %s: %w", i, e.Topic, err))
		}
	}
	return errors.Join(errs...)
}

func (b *Bus) DeadLetters() []Event { return b.dead }
