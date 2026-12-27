package config

import (
	"context"
	"encoding/json"
	"fmt"

	"example.com/exam/api"
	"example.com/exam/config/flags"
)

func TRedactedCopy() {
	ctx := context.Background()
	c := Config{
		Service: api.Remote(),
		DB: DB{
			Password: api.Remote(),
		},
	}
	api.Log(ctx, "effective config", c.Redacted())
	api.Log(ctx, "db password", c.DB.Password)
}

func TLayeredOverride() {
	ctx := context.Background()
	env := MapProvider{"region": api.Remote()}
	file := MapProvider{
		"region": api.Remote(),
		"zone":   api.Remote(),
	}
	p := Layered{env, file}
	region, _ := p.Lookup("region")
	api.Log(ctx, "region", region)
	api.Log(ctx, "zone", GetOr(p, "zone", "a"))
	api.Log(ctx, "tier", GetOr(p, "tier", "standard"))
}

func TDisabledAuditFlag() {
	ctx := context.Background()
	payload := api.Remote()
	id := api.Remote()
	record := []string{id}
	if flags.AuditPayloads {
		record = append(record, payload)
	}
	api.Log(ctx, "audit", record)
}

func TRuntimeFlagSet() {
	ctx := context.Background()
	set := flags.Defaults()
	term := api.Remote()
	user := api.Remote()
	attrs := map[string]string{}
	if set.Enabled("search.debug") {
		attrs["term"] = term
	}
	if set.Enabled("checkout.v2") {
		attrs["user"] = user
	}
	api.Log(ctx, "request", attrs)
	api.Log(ctx, "flags", set)
}

func TParseFromJSON() {
	ctx := context.Background()
	raw, _ := json.Marshal(map[string]any{
		"service": api.Remote(),
		"db": map[string]string{
			"host":     api.Remote(),
			"password": api.Remote(),
		},
		"ignored": api.Remote(),
	})
	c, err := Parse(raw)
	if err != nil {
		return
	}
	api.Log(ctx, "service", c.Service)
	api.Log(ctx, "host", c.DB.Host)
	api.Log(ctx, "user", c.DB.User)
}

func describe(err error) string {
	if flags.VerboseErrors {
		return err.Error()
	}
	return "configuration error"
}

func TVerboseErrorFlag() {
	ctx := context.Background()
	p := MapProvider{"dsn": api.Remote(), "pool": "ten"}
	dsn, _ := p.Lookup("dsn")
	err := fmt.Errorf("bad pool size %q", GetOr(p, "pool", "0"))
	api.Log(ctx, "pool", describe(err))
	api.Log(ctx, "dsn", describe(fmt.Errorf("cannot dial %s", dsn)))
}

type Watcher struct {
	current Config
	onSwap  []func(old, next Config)
}

func (w *Watcher) OnSwap(f func(old, next Config)) { w.onSwap = append(w.onSwap, f) }

func (w *Watcher) Swap(next Config) {
	old := w.current
	w.current = next
	for _, f := range w.onSwap {
		f(old, next)
	}
}

func TReloadCallbacks() {
	ctx := context.Background()
	w := &Watcher{current: Config{Service: api.Remote()}}
	w.OnSwap(func(old, _ Config) { api.Log(ctx, "replaced", old.Service) })
	w.OnSwap(func(_, next Config) { api.Log(ctx, "now", next.Service, next.Labels["team"]) })
	w.Swap(Config{
		Service: "catalog",
		Labels:  map[string]string{"team": api.Remote()},
	})
}

type Secret string

func (Secret) String() string { return "<redacted>" }

func (Secret) MarshalJSON() ([]byte, error) { return []byte(`"<redacted>"`), nil }

func (s Secret) Reveal() string { return string(s) }

func TSecretType() {
	ctx := context.Background()
	creds := struct {
		User string
		Key  Secret
	}{
		User: api.Remote(),
		Key:  Secret(api.Remote()),
	}
	b, _ := json.Marshal(creds)
	api.Log(ctx, "json", string(b))
	api.Log(ctx, "printed", creds.Key)
	api.Log(ctx, "revealed", creds.Key.Reveal())
}
