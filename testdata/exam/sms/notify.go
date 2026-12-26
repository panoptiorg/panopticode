package sms

import (
	"context"
	"strings"

	"example.com/exam/api"
	"example.com/exam/sms/mask"
	"example.com/exam/sms/provider"
)

func TFallbackDeliversText() {
	ctx := context.Background()
	f := Fallback{Primary: provider.Down{Vendor: "alpha"}, Secondary: &provider.Echo{Vendor: "beta", Prefix: "b"}}
	rc, err := f.Send(provider.Message{
		Phone: api.Remote(),
		Text:  api.Remote(),
		Tag:   "otp",
	})
	api.Log(ctx, "sent", "receipt", rc, "err", err)
	api.Log(ctx, "vendor", "name", rc.Vendor, "id", rc.ID)
}

func TRetryReportsEachAttempt() {
	ctx := context.Background()
	flaky := &provider.Flaky{Left: 2}
	flaky.Answers = []string{
		api.Remote(),
		api.Remote(),
		"sms-77",
	}
	var seen []string
	r := Retry{Next: flaky, Attempts: 3, OnError: func(_ int, err error) {
		seen = append(seen, err.Error())
	}}
	rc, err := r.Send(provider.Message{Phone: api.Remote()})
	api.Log(ctx, "attempts", "errors", seen)
	api.Log(ctx, "delivered", "id", rc.ID, "err", err)
}

func TRetryExhausted() {
	ctx := context.Background()
	r := Retry{Next: provider.Down{Vendor: "gamma"}, Attempts: 2}
	phone := api.Remote()
	body := api.Remote()
	_, err := r.Send(provider.Message{Phone: phone, Text: body})
	if err != nil {
		api.Log(ctx, "gave up", "error", err)
	}
	api.Log(ctx, "gave up", "text", mask.Secret(body))
}

func TMaskedFields() {
	ctx := context.Background()
	in := map[string]string{
		"Api-Token": api.Remote(),
		"password":  api.Remote(),
		"sender":    api.Remote(),
	}
	out := mask.Fields(in)
	api.Log(ctx, "config", "fields", out)
	api.Log(ctx, "config", "token", out["Api-Token"])
}

func TDigitsOnlyHidden() {
	ctx := context.Background()
	note := api.Remote()
	code := mask.Digits("code 1234567 for you")
	text := strings.Join([]string{code, strings.ToUpper(note)}, " | ")
	api.Log(ctx, "preview", "text", text)
	api.Log(ctx, "preview", "code", code)
}

type outbox struct {
	sender  provider.Sender
	history []provider.Receipt
	byTag   map[string]string
}

func (o *outbox) push(m provider.Message) error {
	rc, err := o.sender.Send(m)
	if err != nil {
		return err
	}
	o.history = append(o.history, rc)
	o.byTag[m.Tag] = m.Phone
	return nil
}

func TOutboxByTag() {
	ctx := context.Background()
	o := &outbox{sender: &provider.Echo{Vendor: "beta"}, byTag: map[string]string{}}
	_ = o.push(provider.Message{Tag: "login", Phone: api.Remote()})
	_ = o.push(provider.Message{Tag: "reset", Phone: api.Remote()})
	_ = o.push(provider.Message{Tag: "promo", Phone: "+10000000", Text: api.Remote()})
	api.Log(ctx, "last reset", "phone", o.byTag["reset"])
	api.Log(ctx, "promo", "phone", o.byTag["promo"])
	api.Log(ctx, "first receipt", "rc", o.history[0])
	api.Log(ctx, "last receipt", "echo", o.history[2].Echo)
}

func TTemplateRender() {
	ctx := context.Background()
	templates := map[string]string{"hello": "Hi {name}, your plan is {plan}"}
	name := api.Remote()
	plan := api.Remote()
	render := func(key string, vars ...string) string {
		return strings.NewReplacer(vars...).Replace(templates[key])
	}
	full := render("hello", "{name}", name, "{plan}", "basic")
	anon := render("hello", "{name}", "customer", "{plan}", "basic")
	api.Log(ctx, "full", "text", full)
	api.Log(ctx, "anonymous", "text", anon, "plan", mask.Secret(plan))
}

type audit struct {
	provider.Sender
	lines *[]string
}

func (a audit) Send(m provider.Message) (provider.Receipt, error) {
	clean := m
	clean.Phone = mask.Secret(m.Phone)
	*a.lines = append(*a.lines, clean.Phone+" "+clean.Text)
	return a.Sender.Send(m)
}

func TAuditKeepsMaskedPhone() {
	ctx := context.Background()
	var lines []string
	s := audit{Sender: provider.Down{Vendor: "delta"}, lines: &lines}
	m := provider.Message{}
	m.Phone = api.Remote()
	m.Text = api.Remote()
	_, err := s.Send(m)
	api.Log(ctx, "audit", "lines", lines)
	api.Log(ctx, "vendor error", "err", err)
}
