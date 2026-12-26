// Package notify holds the notification channels a service can plug in.
package notify

import (
	"context"
	"fmt"
	"sort"

	"example.com/exam/api"
)

type Message struct {
	To   string
	Text string
}

type Channel interface {
	Send(ctx context.Context, m Message) error
}

type SMS struct{}

func (SMS) Send(ctx context.Context, m Message) error {
	api.Log(ctx, "sms", "to", m.To)
	return nil
}

type Email struct{ From string }

func (e Email) Send(ctx context.Context, m Message) error {
	api.Log(ctx, "email", "from", e.From, "text", m.Text)
	return nil
}

type Null struct{}

func (Null) Send(context.Context, Message) error { return nil }

var channels = map[string]Channel{}

func Register(name string, c Channel) { channels[name] = c }

func Lookup(name string) (Channel, error) {
	c, ok := channels[name]
	if !ok {
		return nil, fmt.Errorf("unknown channel %q", name)
	}
	return c, nil
}

func Names() []string {
	var out []string
	for n := range channels {
		out = append(out, n)
	}
	sort.Strings(out)
	return out
}
