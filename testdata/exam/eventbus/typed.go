package eventbus

type OrderPlaced struct {
	ID      string
	Address string
}

type UserDeleted struct {
	ID     string
	Reason string
}

type Listener interface {
	On(evt any)
}

type Hub struct{ listeners []Listener }

func (h *Hub) Add(l Listener) { h.listeners = append(h.listeners, l) }

func (h *Hub) Emit(evt any) {
	for _, l := range h.listeners {
		l.On(evt)
	}
}
