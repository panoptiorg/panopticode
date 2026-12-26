package wire

import (
	"encoding/json"
	"strings"
	"sync"

	"example.com/exam/api"
	"example.com/exam/wire/codec"
	"example.com/exam/wire/pubsub"
)

type user struct {
	Login    string `json:"login"`
	Password string `json:"-"`
	Phone    string `json:"phone,omitempty"`
}

func TSkippedByTag() {
	in := user{
		Login:    api.Remote(),
		Password: api.Remote(),
	}
	b, err := codec.Encode(in)
	if err != nil {
		return
	}
	api.Log(nil, "encoded", string(b))
	out, err := codec.Decode[user](b)
	api.Log(nil, "decoded", out, err)
}

type publicUser struct {
	Login string `json:"login"`
}

func TNarrowShape() {
	in := user{
		Login: api.Remote(),
		Phone: api.Remote(),
	}
	pub, err := codec.Convert[publicUser](in)
	if err != nil {
		return
	}
	api.Log(nil, "public", pub)
	m, _ := codec.Convert[map[string]string](in)
	api.Log(nil, "phone", m["phone"])
}

type secretText string

func (secretText) MarshalJSON() ([]byte, error) { return []byte(`"***"`), nil }

type credentials struct {
	Client string     `json:"client"`
	Key    secretText `json:"key"`
}

func TCustomMarshal() {
	c := credentials{Client: api.Remote(),
		Key: secretText(api.Remote())}
	b, _ := codec.Encode(c)
	api.Log(nil, "credentials", string(b))
}

type created struct{ Order, Customer string }

type failed struct{ Reason string }

func TEnvelopeByType() {
	queue := []codec.Envelope{
		codec.Seal("created", created{Order: "o-1", Customer: api.Remote()}),
		codec.Seal("failed", failed{Reason: api.Remote()}),
	}
	for _, e := range queue {
		switch e.Type {
		case "created":
			v, _ := codec.Decode[created](e.Body)
			api.Log(nil, "created", v.Customer)
		case "failed":
			v, _ := codec.Decode[failed](e.Body)
			api.Log(nil, "failed", v.Reason)
		}
	}
}

func TTopicRouting() {
	bus := &pubsub.Bus{}
	bus.Subscribe("orders", func(m pubsub.Message) { api.Log(nil, "orders got", string(m.Payload)) })
	bus.Subscribe("users", func(m pubsub.Message) { api.Log(nil, "users got", m.Key, string(m.Payload)) })
	bus.Publish(pubsub.Message{Topic: "orders", Payload: []byte(api.Remote())})
	bus.Publish(pubsub.Message{Topic: "users", Key: "u1", Payload: []byte(api.Remote())})
}

func TWildcardAndCancel() {
	bus := &pubsub.Bus{}
	var all, audit []string
	bus.Subscribe("pay.*", func(m pubsub.Message) { all = append(all, m.Headers["actor"]) })
	cancel := bus.Subscribe("pay.refund", func(m pubsub.Message) { audit = append(audit, m.Headers["actor"]) })
	bus.Publish(pubsub.Message{Topic: "pay.refund", Headers: map[string]string{"actor": api.Remote()}})
	cancel()
	bus.Publish(pubsub.Message{Topic: "pay.refund", Headers: map[string]string{"actor": api.Remote()}})
	bus.Publish(pubsub.Message{Topic: "ship.sent", Headers: map[string]string{"actor": api.Remote()}})
	api.Log(nil, "audit trail", audit)
	api.Log(nil, "payments", strings.Join(all, ","))
}

func TAsyncConsumer() {
	bus := &pubsub.Bus{}
	inbox := make(chan pubsub.Message, 4)
	bus.Subscribe("mail", func(m pubsub.Message) { inbox <- m })
	var wg sync.WaitGroup
	var subjects []string
	wg.Add(1)
	go func() {
		defer wg.Done()
		for m := range inbox {
			subjects = append(subjects, m.Key)
		}
	}()
	bus.Publish(pubsub.Message{
		Topic:   "mail",
		Key:     api.Remote(),
		Payload: []byte(api.Remote()),
	})
	close(inbox)
	wg.Wait()
	api.Log(nil, "subjects", subjects)
}

func TRepublishTransformed() {
	bus := &pubsub.Bus{}
	bus.Subscribe("raw", func(m pubsub.Message) {
		in, err := codec.Decode[map[string]string](m.Payload)
		if err != nil {
			api.Log(nil, "bad message", err)
			return
		}
		delete(in, "ssn")
		b, _ := codec.Encode(in)
		bus.Publish(pubsub.Message{Topic: "clean", Payload: b})
	})
	bus.Subscribe("clean", func(m pubsub.Message) { api.Log(nil, "clean", string(m.Payload)) })
	b, _ := json.Marshal(map[string]string{
		"name": api.Remote(),
		"ssn":  api.Remote(),
	})
	bus.Publish(pubsub.Message{Topic: "raw", Payload: b})
	bus.Publish(pubsub.Message{Topic: "raw", Payload: []byte("{" + api.Remote())})
}
