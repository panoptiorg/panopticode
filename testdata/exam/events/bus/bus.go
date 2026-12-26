// Package bus is an in-process event bus.
package bus

// Event is something that happened to an order.
type Event interface {
	Kind() string
}

// OrderPlaced is raised at checkout.
type OrderPlaced struct {
	ID      string
	Buyer   string
	Address string
	Items   []string
}

// Kind implements Event.
func (OrderPlaced) Kind() string { return "placed" }

// OrderCancelled is raised on cancel.
type OrderCancelled struct {
	ID     string
	Reason string
}

// Kind implements Event.
func (OrderCancelled) Kind() string { return "cancelled" }

// Handler consumes events.
type Handler func(Event)

// Bus delivers events to subscribers in order.
type Bus struct {
	subs map[string][]Handler
}

// New builds a bus.
func New() *Bus { return &Bus{subs: map[string][]Handler{}} }

// Subscribe adds a handler of a kind.
func (b *Bus) Subscribe(kind string, h Handler) {
	b.subs[kind] = append(b.subs[kind], h)
}

// Publish calls the handlers of the event kind.
func (b *Bus) Publish(e Event) {
	for _, h := range b.subs[e.Kind()] {
		h(e)
	}
}
