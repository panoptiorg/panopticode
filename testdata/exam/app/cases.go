package app

import (
	"context"
	"fmt"

	"example.com/exam/api"
	"example.com/exam/app/kit"
)

func TNamedConfigs() {
	c := kit.NewContainer()
	primary := DBConfig{Host: api.Remote(),
		Password: api.Remote()}
	kit.Provide(c, "db.primary", primary)
	replica := DBConfig{
		Host:     api.Remote(),
		Password: "from-vault",
	}
	kit.Provide(c, "db.replica", replica)

	p := kit.MustResolve[DBConfig](c, "db.primary")
	api.Log(nil, "primary", p.Host)
	r := kit.MustResolve[DBConfig](c, "db.replica")
	api.Log(nil, "replica", r)
}

func TModuleWiring() {
	a := kit.New(
		profileModule{p: profile{
			Owner: api.Remote(),
			Token: api.Remote(),
		}},
		greeterModule{},
	)
	err := a.Run(context.Background(), nil)
	api.Log(nil, "registered", a.Container.Names(), err)
}

func TFlushOnStop() {
	buf := &auditBuffer{secret: api.Remote()}
	a := kit.New(auditModule{buf: buf})
	user := api.Remote()
	_ = a.Run(context.Background(), func(context.Context) {
		b := kit.MustResolve[*auditBuffer](a.Container, "audit")
		b.Add("  " + user + "  ")
		b.Add("logout")
	})
}

func TStartRollback() {
	lc := &kit.Lifecycle{}
	region := api.Remote()
	password := api.Remote()
	endpoint := api.Remote()
	lc.Append(kit.Hook{
		Name:    "cache",
		OnStart: func(context.Context) error { return nil },
		OnStop: func(context.Context) error {
			api.Log(nil, "cache stopped", region)
			return nil
		},
	})
	lc.Append(kit.Hook{
		Name: "broker",
		OnStart: func(context.Context) error {
			_ = password
			return fmt.Errorf("dial %q refused", endpoint)
		},
	})
	if err := lc.Start(context.Background()); err != nil {
		api.Log(nil, "startup", err)
	}
}

func TProviderOverride() {
	c := kit.NewContainer()
	kit.Provide(c, "apikey", api.Remote())
	kit.Provide(c, "apikey", api.Remote())
	kit.Provide(c, "tenant", api.Remote())
	api.Log(nil, "key in use", kit.MustResolve[string](c, "apikey"))
	api.Log(nil, "dependencies", c.Names())
}

func TResolveWrongType() {
	c := kit.NewContainer()
	kit.Provide(c, "owner", api.Remote())
	kit.Provide(c, "limits", []string{api.Remote()})

	n, ok := kit.Resolve[int](c, "owner")
	api.Log(nil, "owner as int", n, ok)
	l, ok := kit.Resolve[[]string](c, "limits")
	api.Log(nil, "limits", l, ok)
}

func TDecoratedNotifier() {
	plain := kit.New(mailModule{sender: api.Remote()})
	private := kit.New(mailModule{sender: "noreply"}, privacyModule{})
	recipient := api.Remote()
	body := api.Remote()

	n := kit.MustResolve[Notifier](private.Container, "notifier")
	api.Log(nil, "sent privately", n.Notify(recipient, body))
	p := kit.MustResolve[Notifier](plain.Container, "notifier")
	api.Log(nil, "sent", p.Notify("ops", "restart"))
}

func THealthReport() {
	a := kit.New(
		dbModule{
			status: api.Remote(),
			dsn:    api.Remote(),
		},
		queueModule{broker: api.Remote()},
		greeterModule{},
	)
	report := a.Health()
	api.Log(nil, "db health", report["db"])
	api.Log(nil, "queue health", report["queue"])
}
