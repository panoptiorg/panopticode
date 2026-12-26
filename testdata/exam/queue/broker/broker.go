// Package broker is an in-memory message broker used by the consumers and producers.
package broker

import "sync"

type Message struct {
	Key     string
	Payload string
	Headers map[string]string
}

type Handler func(Message) error

type Broker struct {
	mu     sync.Mutex
	topics map[string][]Message
	subs   map[string][]Handler
	dead   []Message
}

func New() *Broker {
	return &Broker{topics: map[string][]Message{}, subs: map[string][]Handler{}}
}

func (b *Broker) Publish(topic string, m Message) {
	b.mu.Lock()
	defer b.mu.Unlock()
	b.topics[topic] = append(b.topics[topic], m)
}

func (b *Broker) Subscribe(topic string, h Handler) {
	b.mu.Lock()
	defer b.mu.Unlock()
	b.subs[topic] = append(b.subs[topic], h)
}

// Deliver hands every stored message of the topic to every subscriber.
func (b *Broker) Deliver(topic string) {
	b.mu.Lock()
	msgs := b.topics[topic]
	handlers := b.subs[topic]
	b.topics[topic] = nil
	b.mu.Unlock()
	for _, m := range msgs {
		for _, h := range handlers {
			if err := h(m); err != nil {
				b.dead = append(b.dead, m)
			}
		}
	}
}

func (b *Broker) Drain(topic string) []Message {
	b.mu.Lock()
	defer b.mu.Unlock()
	out := b.topics[topic]
	delete(b.topics, topic)
	return out
}

func (b *Broker) DeadLetters() []Message { return b.dead }
