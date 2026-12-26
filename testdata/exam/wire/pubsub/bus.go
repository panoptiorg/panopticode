// Package pubsub is an in-process topic bus.
package pubsub

import (
	"slices"
	"strings"
)

type Message struct {
	Topic   string
	Key     string
	Payload []byte
	Headers map[string]string
}

type subscription struct {
	id      int
	pattern string
	fn      func(Message)
}

type Bus struct {
	subs []subscription
	next int
}

func (b *Bus) Subscribe(pattern string, fn func(Message)) (cancel func()) {
	b.next++
	id := b.next
	b.subs = append(b.subs, subscription{id: id, pattern: pattern, fn: fn})
	return func() {
		b.subs = slices.DeleteFunc(b.subs, func(s subscription) bool { return s.id == id })
	}
}

func matches(pattern, topic string) bool {
	if prefix, ok := strings.CutSuffix(pattern, "*"); ok {
		return strings.HasPrefix(topic, prefix)
	}
	return pattern == topic
}

func (b *Bus) Publish(m Message) {
	for _, s := range b.subs {
		if matches(s.pattern, m.Topic) {
			s.fn(m)
		}
	}
}
