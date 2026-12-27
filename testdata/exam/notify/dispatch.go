package notify

import (
	"errors"
	"fmt"

	"example.com/exam/notify/channel"
)

type Masked struct{ Next channel.Sender }

func (m Masked) Send(msg channel.Message) error {
	msg.Phone = "+7*******"
	msg.To = "hidden"
	return m.Next.Send(msg)
}

type Prefixed struct {
	channel.Sender
	Prefix string
}

func (p Prefixed) Send(msg channel.Message) error {
	msg.Subject = p.Prefix + ": " + msg.Subject
	return p.Sender.Send(msg)
}

type Fallback []channel.Sender

func (f Fallback) Send(msg channel.Message) error {
	var all []error
	for i, s := range f {
		err := s.Send(msg)
		if err == nil {
			return nil
		}
		all = append(all, fmt.Errorf("attempt %d: %w", i+1, err))
	}
	return errors.Join(all...)
}
