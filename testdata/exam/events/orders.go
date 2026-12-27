package events

import (
	"context"
	"encoding/json"

	"example.com/exam/api"
	"example.com/exam/events/bus"
)

type mailer struct {
	sent []string
}

func (m *mailer) onPlaced(e bus.Event) {
	p, ok := e.(bus.OrderPlaced)
	if !ok {
		return
	}
	m.sent = append(m.sent, "to "+p.Buyer)
}

// TSubscribers lets the mailer see the buyer only.
func TSubscribers() {
	b := bus.New()
	m := &mailer{}
	b.Subscribe("placed", m.onPlaced)
	b.Publish(bus.OrderPlaced{
		ID:      "o1",
		Buyer:   api.Remote(),
		Address: api.Remote(),
	})
	b.Publish(bus.OrderCancelled{ID: "o1", Reason: api.Remote()})
	api.Log(context.Background(), "mails", m.sent)
	api.Log(context.Background(), "mail count", len(m.sent))
}

// TKindRouting has one handler per kind.
func TKindRouting() {
	b := bus.New()
	var reasons, addresses []string
	b.Subscribe("cancelled", func(e bus.Event) {
		reasons = append(reasons, e.(bus.OrderCancelled).Reason)
	})
	b.Subscribe("placed", func(e bus.Event) {
		addresses = append(addresses, e.(bus.OrderPlaced).Address)
	})
	b.Publish(bus.OrderCancelled{ID: "o2", Reason: api.Remote()})
	b.Publish(bus.OrderPlaced{ID: "o3",
		Address: api.Remote(),
		Buyer:   api.Remote(),
	})
	api.Log(context.Background(), "reasons", reasons)
	api.Log(context.Background(), "addresses", addresses)
}

func describe(e bus.Event) string {
	switch v := e.(type) {
	case bus.OrderPlaced:
		return v.Kind() + " " + v.ID
	case bus.OrderCancelled:
		return v.Kind() + " " + v.Reason
	default:
		return "unknown"
	}
}

// TTypeSwitch describes two events with one helper.
func TTypeSwitch() {
	placed := bus.OrderPlaced{
		ID:    api.Remote(),
		Buyer: api.Remote(),
	}
	cancelled := bus.OrderCancelled{
		ID:     api.Remote(),
		Reason: api.Remote(),
	}
	api.Log(context.Background(), "placed", describe(placed))
	api.Log(context.Background(), "cancelled", describe(cancelled))
}

type envelope struct {
	Kind    string          `json:"kind"`
	Payload json.RawMessage `json:"payload"`
	Trace   string          `json:"trace"`
}

func encode(e bus.Event, trace string) ([]byte, error) {
	body, err := json.Marshal(e)
	if err != nil {
		return nil, err
	}
	return json.Marshal(envelope{Kind: e.Kind(), Payload: body, Trace: trace})
}

// TEnvelopeRoundTrip sends an event as JSON and reads it on the other side.
func TEnvelopeRoundTrip() {
	raw, err := encode(bus.OrderPlaced{ID: "o4", Buyer: api.Remote()},
		api.Remote())
	if err != nil {
		return
	}
	var env envelope
	if err := json.Unmarshal(raw, &env); err != nil {
		return
	}
	var placed bus.OrderPlaced
	if err := json.Unmarshal(env.Payload, &placed); err != nil {
		return
	}
	api.Log(context.Background(), "buyer", placed.Buyer)
	api.Log(context.Background(), "trace", env.Trace)
	api.Log(context.Background(), "payload", string(env.Payload))
}
