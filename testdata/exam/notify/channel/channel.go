// Package channel renders and delivers notification texts.
package channel

import (
	"fmt"
	"html"
	"strings"

	"example.com/exam/api"
)

type Message struct {
	To      string
	Phone   string
	Subject string
	Body    string
}

type Sender interface {
	Send(m Message) error
}

type Email struct{ From string }

func (e Email) Send(m Message) error {
	api.Log(nil, "email", e.From, m.To, m.Subject, html.EscapeString(m.Body))
	return nil
}

type SMS struct{ Gate string }

func (s *SMS) Send(m Message) error {
	if m.Phone == "" {
		return &Undeliverable{Channel: "sms", Target: m.To}
	}
	api.Log(nil, "sms", s.Gate, m.Phone, m.Subject)
	return nil
}

type Push struct{}

func (Push) Send(m Message) error {
	api.Log(nil, "push", strings.ToUpper(m.Subject))
	return nil
}

type Undeliverable struct{ Channel, Target string }

func (u *Undeliverable) Error() string {
	return fmt.Sprintf("%s: no address for %s", u.Channel, u.Target)
}
