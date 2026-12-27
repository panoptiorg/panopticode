package notify

import (
	"context"
	"errors"
	"fmt"
	"strings"

	"example.com/exam/api"
	"example.com/exam/notify/channel"
)

func TEmailAndPushFromSameMessage() {
	m := channel.Message{
		To:      api.Remote(),
		Phone:   api.Remote(),
		Subject: "statement",
		Body:    api.Remote(),
	}
	_ = channel.Email{From: "bank"}.Send(m)
	_ = channel.Push{}.Send(m)
}

func TMaskedSms() {
	ctx := context.Background()
	m := channel.Message{
		To:      api.Remote(),
		Phone:   api.Remote(),
		Subject: api.Remote(),
	}
	s := Masked{Next: &channel.SMS{Gate: "g1"}}
	err := s.Send(m)
	api.Log(ctx, "caller keeps", m.Phone, err)
}

func TFallbackErrors() {
	ctx := context.Background()
	m := channel.Message{To: api.Remote(),
		Body: api.Remote()}
	f := Fallback{&channel.SMS{Gate: "a"}, &channel.SMS{Gate: "b"}}
	err := f.Send(m)
	var u *channel.Undeliverable
	if errors.As(err, &u) {
		api.Log(ctx, "target", u.Target)
		api.Log(ctx, "channel", u.Channel)
	}
	api.Log(ctx, "report", err)
}

func TPrefixDecoratorChain() {
	tenant := api.Remote()
	var s channel.Sender = Prefixed{
		Sender: Prefixed{Sender: channel.Push{}, Prefix: "urgent"},
		Prefix: tenant,
	}
	_ = s.Send(channel.Message{Subject: api.Remote(),
		Body: api.Remote()})
}

type templates map[string]func(name, amount string) string

func TTemplatePerLocale() {
	ctx := context.Background()
	signature := api.Remote()
	t := templates{
		"ru": func(name, amount string) string {
			return fmt.Sprintf("%s, списано %s. %s", name, amount, signature)
		},
		"en": func(name, amount string) string { return fmt.Sprintf("Dear %s, you paid %s", name, amount) },
	}
	name := api.Remote()
	amount := api.Remote()
	api.Log(ctx, "en", t["en"](name, "5 EUR"))
	api.Log(ctx, "ru", t["ru"]("клиент", amount))
}

type outbox struct {
	sent   []string
	failed map[string]error
}

func (o *outbox) deliver(s channel.Sender, m channel.Message) {
	if err := s.Send(m); err != nil {
		o.failed[m.Subject] = err
		return
	}
	o.sent = append(o.sent, m.Subject)
}

func TOutboxSentAndFailed() {
	ctx := context.Background()
	o := &outbox{failed: map[string]error{}}
	o.deliver(channel.Push{}, channel.Message{Subject: api.Remote()})
	o.deliver(&channel.SMS{}, channel.Message{Subject: "otp", To: api.Remote()})
	api.Log(ctx, "sent", o.sent)
	api.Log(ctx, "failed", o.failed["otp"])
}

type digest struct {
	lines []string
	count int
}

func (d *digest) add(s string) *digest {
	d.lines = append(d.lines, "- "+strings.TrimSpace(s))
	d.count++
	return d
}

func (d *digest) String() string { return strings.Join(d.lines, "\n") }

func TDigestBuilderCounts() {
	ctx := context.Background()
	d := &digest{}
	d.add(api.Remote()).
		add("system maintenance").
		add(api.Remote())
	api.Log(ctx, "count", d.count)
	api.Log(ctx, "second", d.lines[1])
	api.Log(ctx, "digest", d)
}

type pref struct {
	channel string
	address string
}

func TPreferenceSwitch() {
	ctx := context.Background()
	prefs := []pref{
		{"email", api.Remote()},
		{"sms", api.Remote()},
		{"fax", api.Remote()},
	}
	var mails, phones []string
	skipped := 0
	for _, p := range prefs {
		switch p.channel {
		case "email":
			mails = append(mails, p.address)
		case "sms":
			phones = append(phones, p.address)
		default:
			skipped++
		}
	}
	api.Log(ctx, "mails", mails)
	api.Log(ctx, "phones", phones)
	api.Log(ctx, "skipped", skipped)
}
