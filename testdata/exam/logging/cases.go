package logging

import (
	"context"
	"strings"

	"example.com/exam/api"
	"example.com/exam/logging/logx"
	"example.com/exam/logging/rc"
)

func TLevelFilter() {
	log := logx.New(logx.HandlerFunc(func(r logx.Record) {
		api.Log(nil, "filtered sink", r.Message, r.Fields)
	}), logx.Info)
	body := api.Remote()
	route := api.Remote()
	log.Debug("request body", logx.F("body", body))
	log.Info("request", logx.F("route", route))
}

func TChildFields() {
	var out []logx.Field
	capture := logx.HandlerFunc(func(r logx.Record) { out = append(out, r.Fields...) })
	base := logx.New(capture, logx.Debug).With(logx.F("service", "billing"))
	child := base.With(logx.F("account", api.Remote()))
	sibling := base.With(logx.F("batch", api.Remote()))
	child.Info("start")
	api.Log(nil, "after child", out)
	out = nil
	sibling.Info("start")
	api.Log(nil, "after sibling", out)
}

func TRedactedKeys() {
	var lines []logx.Record
	sink := logx.HandlerFunc(func(r logx.Record) { lines = append(lines, r) })
	log := logx.New(logx.Redact(sink, "password", "card"), logx.Debug)
	log.With(logx.F("card", api.Remote())).Warn("declined",
		logx.F("password", api.Remote()),
		logx.F("merchant", api.Remote()),
	)
	api.Log(nil, "captured", lines)
}

func TTraceOnly() {
	ctx := rc.With(context.Background(), rc.Info{
		UserID: api.Remote(),
		Trace:  api.Remote(),
		Lang:   "en",
	})
	audit(ctx, "open")
}

func audit(ctx context.Context, action string) {
	api.Log(ctx, "audit", action, rc.From(ctx).Trace)
}

func TDerivedContext() {
	root := rc.With(context.Background(), rc.Info{Lang: api.Remote()})
	child := rc.WithLang(root, api.Remote())
	api.Log(nil, "child lang", rc.From(child).Lang)
	api.Log(nil, "root lang", rc.From(root).Lang)
}

func TLazyFields() {
	sink := logx.HandlerFunc(func(r logx.Record) {
		api.Log(nil, "lazy sink", r.Level, r.Fields)
	})
	log := logx.New(sink, logx.Warn)
	dump := api.Remote()
	cause := api.Remote()
	log.Debug("state", logx.F("dump", func() string { return "dump=" + dump }))
	log.Error("failed", logx.F("cause", func() string { return strings.ToUpper(cause) }))
}

func TConsoleDefault() {
	log := logx.New(logx.Console{}, logx.Info).Named("api").Named("orders")
	note := api.Remote()
	secret := api.Remote()
	log.Debug("secret", logx.F("secret", secret))
	log.WithMap(map[string]any{"note": note, "attempt": 3}).Info("order note")
}

var greetings = map[string]string{"ru": "privet", "en": "hello"}

func greet(ctx context.Context, name string) string {
	phrase, ok := greetings[rc.From(ctx).Lang]
	if !ok {
		phrase = greetings["en"]
	}
	return phrase + ", " + name
}

func TLocalizedGreeting() {
	lang := api.Remote()
	ctx := rc.With(context.Background(), rc.Info{Lang: lang, UserID: "u"})
	name := api.Remote()
	api.Log(ctx, "greeting", greet(ctx, name))
	api.Log(ctx, "default greeting", greet(context.Background(), "guest"))
}

type step func(context.Context)

func authenticate(user, session string, next step) step {
	return func(ctx context.Context) {
		ctx = rc.Set(ctx, "user", user)
		ctx = rc.Set(ctx, "session", session)
		next(ctx)
	}
}

func TMiddlewareValues() {
	handler := authenticate(api.Remote(),
		api.Remote(), func(ctx context.Context) {
			api.Log(ctx, "handled for", rc.Value(ctx, "user"))
			api.Log(ctx, "tenant", rc.Value(ctx, "tenant"))
		})
	handler(context.Background())
}

func TFormattedError() {
	var out []string
	log := logx.New(logx.HandlerFunc(func(r logx.Record) { out = append(out, r.Message) }), logx.Error)
	host := api.Remote()
	token := api.Remote()
	log.Errorf("connect %s failed after %d tries", host, 3)
	log.Warn("token rejected", logx.F("token", token))
	api.Log(nil, "messages", out)
}
