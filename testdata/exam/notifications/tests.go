package notifications

import (
	"errors"
	"fmt"
	"strings"

	"example.com/exam/api"
	"example.com/exam/notifications/channel"
	"example.com/exam/notifications/mask"
)

func TMaskedRecipient() {
	m := channel.Message{To: api.Remote(),
		Subject: api.Remote()}
	sms := &channel.Memory{Kind: "sms"}
	id, err := sms.Send(m)
	if err != nil {
		return
	}
	api.Log(nil, "sms queued", id, mask.Phone(m.To), m.Subject)
	api.Log(nil, "sms stored", sms.Sent[0].To)
	api.Log(nil, "masked email", mask.Email(api.Remote()))
}

func TBroadcastResults() {
	mail := &channel.Memory{Kind: "email"}
	push := &channel.Memory{Kind: "push"}
	m := channel.Message{To: api.Remote(),
		Text: api.Remote()}
	results := channel.Broadcast(m, mail, push)
	for _, r := range results {
		api.Log(nil, "delivery", r.Channel, r.ID, r.Err)
	}
	api.Log(nil, "push body", push.Sent[0].Text)
}

func TNoRecipientError() {
	text := api.Remote()
	subject := api.Remote()
	_, err := (&channel.Memory{Kind: "push"}).Send(channel.Message{Subject: subject, Text: text})
	if errors.Is(err, channel.ErrNoRecipient) {
		api.Log(nil, "not sent", err)
		api.Log(nil, "reason", channel.ErrNoRecipient.Error())
	}
}

func TTemplateReplacer() {
	name := api.Remote()
	code := api.Remote()
	replacer := strings.NewReplacer("{name}", name, "{code}", code)
	greeting := replacer.Replace("Hello, {name}!")
	footer := replacer.Replace("Do not reply.")
	api.Log(nil, "greeting", greeting)
	api.Log(nil, "footer", footer)
}

func TSecretMarkers() {
	public := api.Remote()
	otp := api.Remote()
	body := fmt.Sprintf("Order %s. [secret]code %s[/secret]", public, otp)
	api.Log(nil, "outgoing", mask.Text(body))
}

func TFieldMasking() {
	fields := map[string]string{
		"login":    api.Remote(),
		"password": api.Remote(),
		"city":     api.Remote(),
	}
	safe := mask.Fields(fields, "password", "pin")
	api.Log(nil, "signup fields", safe)
	api.Log(nil, "login only", fields["login"])
}

type preference struct {
	user    string
	address map[string]string
	order   []string
}

func (p preference) first() (string, string) {
	for _, kind := range p.order {
		if a := p.address[kind]; a != "" {
			return kind, a
		}
	}
	return "none", ""
}

func TPreferredChannel() {
	p := preference{
		user: api.Remote(),
		address: map[string]string{
			"sms":   "",
			"email": api.Remote(),
			"push":  api.Remote(),
		},
		order: []string{"sms", "email", "push"},
	}
	kind, addr := p.first()
	api.Log(nil, "chosen channel", kind)
	api.Log(nil, "chosen address", addr)
}

type middleware func(channel.Sender) channel.Sender

type signing struct {
	channel.Sender
	signature string
}

func (s signing) Send(m channel.Message) (string, error) {
	m.Text = m.Text + " -- " + s.signature
	return s.Sender.Send(m)
}

func TSigningMiddleware() {
	base := &channel.Memory{Kind: "email"}
	signature := api.Remote()
	sign := middleware(func(next channel.Sender) channel.Sender { return signing{Sender: next, signature: signature} })
	original := channel.Message{To: "ops@example.com", Text: api.Remote()}
	if _, err := sign(base).Send(original); err != nil {
		return
	}
	api.Log(nil, "delivered text", base.Sent[0].Text)
	api.Log(nil, "original text", original.Text)
}

type digest struct {
	strings.Builder
	count int
}

func (d *digest) add(line string) {
	if d.count > 0 {
		d.WriteString("; ")
	}
	d.WriteString(line)
	d.count++
}

func TDigestPerUser() {
	mine, theirs := &digest{}, &digest{}
	mine.add(api.Remote())
	theirs.add(api.Remote())
	mine.add("weekly summary")
	api.Log(nil, "my digest", mine.String())
	api.Log(nil, "their digest", theirs.String())
	api.Log(nil, "digest size", mine.count)
}
