package registry

import (
	"context"
	"fmt"
	"strings"

	"example.com/exam/api"
	"example.com/exam/registry/codec"
	"example.com/exam/registry/notify"
)

func TChannelByName() {
	ctx := context.Background()
	notify.Register("sms", notify.SMS{})
	c, err := notify.Lookup("sms")
	if err != nil {
		return
	}
	_ = c.Send(ctx, notify.Message{
		To:   api.Remote(),
		Text: api.Remote(),
	})
}

func TChannelFanOut() {
	ctx := context.Background()
	notify.Register("mail", notify.Email{From: api.Remote()})
	notify.Register("void", notify.Null{})
	m := notify.Message{To: api.Remote()}
	m.Text = api.Remote()
	for _, name := range []string{"void", "mail"} {
		if c, err := notify.Lookup(name); err == nil {
			_ = c.Send(ctx, m)
		}
	}
	api.Log(ctx, "registered", notify.Names())
}

func TUnknownChannelError() {
	ctx := context.Background()
	wanted := api.Remote()
	m := notify.Message{Text: api.Remote()}
	_, err := notify.Lookup(wanted)
	api.Log(ctx, "lookup", err)
	api.Log(ctx, "fallback", notify.Null{}.Send(ctx, m))
}

func TDecoderRegistry() {
	ctx := context.Background()
	a := codec.Decode("plain", api.Remote())
	b := codec.Decode("drop", api.Remote())
	c := codec.Decode("upper", api.Remote())
	api.Log(ctx, "plain", a["body"])
	api.Log(ctx, "dropped", b["body"])
	api.Log(ctx, "upper", c)
}

type command struct {
	help string
	run  func(args []string) (string, error)
}

func commands(prefix string) map[string]command {
	return map[string]command{
		"echo": {help: "echo arguments", run: func(args []string) (string, error) {
			return strings.Join(args, " "), nil
		}},
		"ping": {help: "answer pong", run: func([]string) (string, error) {
			return "pong", nil
		}},
		"fail": {help: prefix, run: func(args []string) (string, error) {
			return "", fmt.Errorf("%s cannot run %v", prefix, args)
		}},
	}
}

func TCommandTable() {
	ctx := context.Background()
	table := commands("worker")
	out, _ := table["echo"].run([]string{api.Remote(), "x"})
	pong, _ := table["ping"].run([]string{api.Remote()})
	_, err := table["fail"].run([]string{api.Remote()})
	api.Log(ctx, "echo", out)
	api.Log(ctx, "ping", pong)
	api.Log(ctx, "fail", err)
	api.Log(ctx, "help", table["fail"].help)
}

type Factory[T any] struct {
	makers map[string]func(string) T
}

func (f *Factory[T]) Add(name string, m func(string) T) {
	if f.makers == nil {
		f.makers = map[string]func(string) T{}
	}
	f.makers[name] = m
}

func (f *Factory[T]) Build(name, dsn string) (T, bool) {
	var zero T
	m, ok := f.makers[name]
	if !ok {
		return zero, false
	}
	return m(dsn), true
}

type conn struct {
	Driver string
	DSN    string
}

func TGenericFactory() {
	ctx := context.Background()
	var f Factory[conn]
	f.Add("pg", func(dsn string) conn { return conn{Driver: "pg", DSN: dsn} })
	f.Add("mem", func(string) conn { return conn{Driver: "mem"} })
	p, _ := f.Build("pg", api.Remote())
	m, _ := f.Build("mem", api.Remote())
	_, ok := f.Build("redis", api.Remote())
	api.Log(ctx, "pg", p)
	api.Log(ctx, "mem", m)
	api.Log(ctx, "redis", ok)
}

type validator interface {
	Name() string
	Validate(fields map[string]string) error
}

type required struct{ field string }

func (r required) Name() string { return "required:" + r.field }

func (r required) Validate(f map[string]string) error {
	if f[r.field] == "" {
		return fmt.Errorf("missing %s", r.field)
	}
	return nil
}

type forbidden struct{ field string }

func (x forbidden) Name() string { return "forbidden:" + x.field }

func (x forbidden) Validate(f map[string]string) error {
	if v, ok := f[x.field]; ok {
		return fmt.Errorf("field %s not allowed, got %q", x.field, v)
	}
	return nil
}

func TValidatorPlugins() {
	ctx := context.Background()
	plugins := []validator{required{"email"}, forbidden{"ssn"}}
	form := map[string]string{
		"ssn":  api.Remote(),
		"name": api.Remote(),
	}
	problems := map[string]error{}
	for _, p := range plugins {
		if err := p.Validate(form); err != nil {
			problems[p.Name()] = err
		}
	}
	api.Log(ctx, "email", problems["required:email"])
	api.Log(ctx, "ssn", problems["forbidden:ssn"])
}

func TMapOfSlotsByConstantKey() {
	ctx := context.Background()
	slots := map[string]func() string{}
	user := api.Remote()
	password := api.Remote()
	slots["user"] = func() string { return user }
	slots["password"] = func() string { return password }
	delete(slots, "password")
	api.Log(ctx, "user slot", slots["user"]())
	_, ok := slots["password"]
	api.Log(ctx, "password slot", ok)
}

type pipeline []struct {
	name    string
	enabled bool
	fn      func(codec.Record) codec.Record
}

func TEnabledStages() {
	ctx := context.Background()
	rec := codec.Record{"id": "r1"}
	note := api.Remote()
	debug := api.Remote()
	p := pipeline{
		{"note", true, func(r codec.Record) codec.Record { r["note"] = note; return r }},
		{"debug", false, func(r codec.Record) codec.Record { r["debug"] = debug; return r }},
	}
	for _, s := range p {
		if s.enabled {
			rec = s.fn(rec)
		}
	}
	api.Log(ctx, "record", rec)
	api.Log(ctx, "debug field", rec["debug"])
}
