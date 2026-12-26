package app

import (
	"context"
	"strings"

	"example.com/exam/api"
	"example.com/exam/app/kit"
)

type DBConfig struct {
	Host     string
	Password string
}

type Notifier interface {
	Notify(to, text string) string
}

type smtpNotifier struct{ from string }

func (n smtpNotifier) Notify(to, text string) string { return n.from + " -> " + to + ": " + text }

type maskingNotifier struct{ next Notifier }

func (m maskingNotifier) Notify(_, text string) string { return m.next.Notify("***", text) }

type mailModule struct{ sender string }

func (m mailModule) Name() string { return "mail" }

func (m mailModule) Register(c *kit.Container, _ *kit.Lifecycle) {
	kit.Provide[Notifier](c, "notifier", smtpNotifier{from: m.sender})
}

type privacyModule struct{}

func (privacyModule) Name() string { return "privacy" }

func (privacyModule) Register(c *kit.Container, _ *kit.Lifecycle) {
	kit.Decorate(c, "notifier", func(n Notifier) Notifier { return maskingNotifier{next: n} })
}

type profile struct {
	Owner string
	Token string
}

type profileModule struct{ p profile }

func (m profileModule) Name() string { return "profile" }

func (m profileModule) Register(c *kit.Container, _ *kit.Lifecycle) {
	kit.Provide(c, "profile", &m.p)
}

type greeterModule struct{}

func (greeterModule) Name() string { return "greeter" }

func (greeterModule) Register(c *kit.Container, lc *kit.Lifecycle) {
	lc.Append(kit.Hook{
		Name: "greeter",
		OnStart: func(context.Context) error {
			p := kit.MustResolve[*profile](c, "profile")
			api.Log(nil, "greeter ready", p.Owner)
			return nil
		},
	})
}

type auditBuffer struct {
	entries []string
	secret  string
}

func (b *auditBuffer) Add(s string) { b.entries = append(b.entries, strings.TrimSpace(s)) }

type auditModule struct{ buf *auditBuffer }

func (auditModule) Name() string { return "audit" }

func (m auditModule) Register(c *kit.Container, lc *kit.Lifecycle) {
	kit.Provide(c, "audit", m.buf)
	lc.Append(kit.Hook{
		Name: "audit",
		OnStop: func(context.Context) error {
			m.buf.secret = ""
			api.Log(nil, "audit flush", m.buf.entries)
			api.Log(nil, "audit closed", m.buf.secret)
			return nil
		},
	})
}

type dbModule struct{ status, dsn string }

func (dbModule) Name() string { return "db" }

func (dbModule) Register(*kit.Container, *kit.Lifecycle) {}

func (m dbModule) Health() string { return "up as " + m.status }

type queueModule struct{ broker string }

func (queueModule) Name() string { return "queue" }

func (queueModule) Register(*kit.Container, *kit.Lifecycle) {}

func (m queueModule) Health() string { return "configured" }
