package queue

import (
	"encoding/json"
	"errors"
	"fmt"
	"strings"

	"example.com/exam/api"
	"example.com/exam/queue/broker"
)

func TTopicRouting() {
	b := broker.New()
	orderID := api.Remote()
	email := api.Remote()
	b.Publish("orders", broker.Message{Key: "o", Payload: orderID})
	b.Publish("mail", broker.Message{Key: "m", Payload: email})
	for _, m := range b.Drain("orders") {
		api.Log(nil, "order consumer", m.Payload)
	}
	for _, m := range b.Drain("mail") {
		api.Log(nil, "mail consumer", m.Payload)
	}
}

func TSubscriberUsesKeyOnly() {
	b := broker.New()
	b.Subscribe("audit", func(m broker.Message) error {
		api.Log(nil, "audit key", m.Key)
		return nil
	})
	b.Subscribe("audit", func(m broker.Message) error {
		api.Log(nil, "audit body", m.Payload, m.Headers["trace"])
		return nil
	})
	b.Publish("audit", broker.Message{
		Key:     "user-events",
		Payload: api.Remote(),
		Headers: map[string]string{"trace": api.Remote(),
			"tenant": api.Remote()},
	})
	b.Deliver("audit")
}

var errRejected = errors.New("rejected")

func TDeadLetterQueue() {
	b := broker.New()
	b.Subscribe("payments", func(m broker.Message) error {
		if m.Headers["currency"] != "eur" {
			return errRejected
		}
		return nil
	})
	b.Publish("payments", broker.Message{Key: "a", Payload: api.Remote(), Headers: map[string]string{"currency": "eur"}})
	b.Publish("payments", broker.Message{Key: "b", Payload: api.Remote(), Headers: map[string]string{"currency": "xxx"}})
	b.Deliver("payments")
	for _, m := range b.DeadLetters() {
		api.Log(nil, "dead letter", m.Payload)
	}
	api.Log(nil, "rejected error", errRejected)
}

type userCreated struct {
	ID       string `json:"id"`
	Phone    string `json:"phone"`
	Password string `json:"-"`
}

func TEnvelopeDecode() {
	b := broker.New()
	ev := userCreated{ID: api.Remote(),
		Phone:    api.Remote(),
		Password: api.Remote()}
	raw, err := json.Marshal(ev)
	if err != nil {
		return
	}
	b.Publish("users", broker.Message{Payload: string(raw)})
	for _, m := range b.Drain("users") {
		var got userCreated
		if err := json.Unmarshal([]byte(m.Payload), &got); err != nil {
			continue
		}
		api.Log(nil, "consumed user", got.ID)
		api.Log(nil, "consumed secret", got.Password)
		api.Log(nil, "raw payload", m.Payload)
	}
}

type redactor struct{ next broker.Handler }

func (r redactor) handle(m broker.Message) error {
	m.Payload = "[redacted]"
	return r.next(m)
}

func TRedactingMiddleware() {
	b := broker.New()
	sink := func(m broker.Message) error {
		api.Log(nil, "behind redactor", m.Key, m.Payload)
		return nil
	}
	b.Subscribe("cards", redactor{next: sink}.handle)
	msg := broker.Message{Key: api.Remote(),
		Payload: api.Remote()}
	b.Publish("cards", msg)
	b.Deliver("cards")
	api.Log(nil, "producer side", msg.Payload)
}

type producer struct {
	b      *broker.Broker
	topic  string
	source string
}

func newProducer(b *broker.Broker, topic, source string) *producer {
	return &producer{b: b, topic: topic, source: source}
}

func (p *producer) send(key, body string) {
	p.b.Publish(p.topic, broker.Message{Key: key, Payload: body, Headers: map[string]string{"source": p.source}})
}

func TTwoProducers() {
	b := broker.New()
	web := newProducer(b, "web", api.Remote())
	cron := newProducer(b, "cron", "scheduler")
	web.send("k1", "page viewed")
	cron.send("k2", api.Remote())
	for _, m := range b.Drain("web") {
		api.Log(nil, "web source header", m.Headers["source"])
		api.Log(nil, "web body", m.Payload)
	}
	for _, m := range b.Drain("cron") {
		api.Log(nil, "cron source header", m.Headers["source"])
		api.Log(nil, "cron body", m.Payload)
	}
}

type command interface{ apply(*ledger) }

type deposit struct{ account, note string }
type rename struct{ account, owner string }

type ledger struct {
	notes  map[string][]string
	owners map[string]string
}

func (d deposit) apply(l *ledger) { l.notes[d.account] = append(l.notes[d.account], d.note) }
func (r rename) apply(l *ledger)  { l.owners[r.account] = r.owner }

func TCommandDispatch() {
	ch := make(chan command, 4)
	ch <- deposit{account: "acc-1", note: api.Remote()}
	ch <- rename{account: "acc-1", owner: api.Remote()}
	ch <- deposit{account: "acc-2", note: api.Remote()}
	close(ch)
	l := &ledger{notes: map[string][]string{}, owners: map[string]string{}}
	for c := range ch {
		c.apply(l)
	}
	api.Log(nil, "statement", strings.Join(l.notes["acc-1"], "; "))
	api.Log(nil, "owner", l.owners["acc-1"])
	api.Log(nil, "owner of second", l.owners["acc-2"])
}

type envelope struct {
	kind string
	body any
}

type signup struct{ login string }
type payment struct{ card string }

func handleEnvelope(e envelope) {
	switch body := e.body.(type) {
	case signup:
		api.Log(nil, "signup", body.login)
	case payment:
		api.Log(nil, "payment", e.kind, fmt.Sprintf("card=%s", "****"))
		_ = body.card
	case string:
		api.Log(nil, "plain", body)
	}
}

func TTypeSwitchConsumer() {
	in := []envelope{
		{kind: "signup", body: signup{login: api.Remote()}},
		{kind: "payment", body: payment{card: api.Remote()}},
		{kind: "text", body: api.Remote()},
	}
	for _, e := range in {
		handleEnvelope(e)
	}
}

func TFanOutCopies() {
	original := broker.Message{Key: "evt", Headers: map[string]string{"user": api.Remote()}}
	forAnalytics := original
	forAnalytics.Headers = map[string]string{"user": "anonymous"}
	forBilling := original
	forBilling.Payload = api.Remote()
	b := broker.New()
	b.Publish("analytics", forAnalytics)
	b.Publish("billing", forBilling)
	analytics := b.Drain("analytics")
	billing := b.Drain("billing")
	api.Log(nil, "analytics", analytics)
	api.Log(nil, "billing", billing)
	api.Log(nil, "original payload", original.Payload)
}
