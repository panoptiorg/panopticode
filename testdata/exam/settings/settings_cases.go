package settings

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"strconv"
	"strings"
	"sync"

	"example.com/exam/api"
)

func TMergePrefersExplicit() {
	ctx := context.Background()
	def := Config{Endpoint: api.Remote(),
		Owner: api.Remote()}
	cfg := Config{Endpoint: api.Remote()}
	got := Merge(cfg, def)
	api.Log(ctx, "endpoint", got.Endpoint)
	api.Log(ctx, "owner", got.Owner)
}

func TMergeHeaderOverride() {
	ctx := context.Background()
	def := Config{Headers: map[string]string{"x-team": api.Remote(),
		"x-env": api.Remote()}}
	cfg := Config{Headers: map[string]string{
		"x-env":   "prod",
		"x-trace": api.Remote(),
	}}
	got := Merge(cfg, def)
	api.Log(ctx, "env", got.Headers["x-env"])
	api.Log(ctx, "team", got.Headers["x-team"])
	api.Log(ctx, "trace", got.Headers["x-trace"])
	api.Log(ctx, "default env", def.Headers["x-env"])
}

func TFunctionalOptions() {
	ctx := context.Background()
	owner := api.Remote()
	header := api.Remote()
	c := Build(WithOwner(owner), WithHeader("x-client", header))
	api.Log(ctx, "summary", c)
	api.Log(ctx, "headers", c.Headers)
}

func TStringerHidesToken() {
	ctx := context.Background()
	c := Config{Endpoint: "e", Token: api.Remote(),
		Owner: api.Remote()}
	api.Log(ctx, "config", c)
	api.Log(ctx, "owner only", Redacted(c).Owner)
}

func TSharedRetryPointer() {
	ctx := context.Background()
	def := Config{Retry: &Retry{Attempts: 3}}
	a := Merge(Config{}, def)
	b := Merge(Config{Retry: &Retry{Attempts: 1, Reason: "batch"}}, def)
	a.Retry.Reason = api.Remote()
	b.Token = api.Remote()
	api.Log(ctx, "default reason", def.Retry.Reason)
	api.Log(ctx, "b reason", b.Retry.Reason)
}

type layer interface {
	lookup(key string) (string, bool)
}

type mapLayer map[string]string

func (m mapLayer) lookup(k string) (string, bool) { v, ok := m[k]; return v, ok }

type prefixLayer struct {
	prefix string
	next   layer
}

func (p prefixLayer) lookup(k string) (string, bool) { return p.next.lookup(p.prefix + k) }

type chain []layer

func (c chain) lookup(k string) (string, bool) {
	for _, l := range c {
		if v, ok := l.lookup(k); ok {
			return v, true
		}
	}
	return "", false
}

func TLayeredLookup() {
	ctx := context.Background()
	env := mapLayer{"app.region": api.Remote()}
	file := mapLayer{"region": api.Remote(),
		"zone": api.Remote()}
	c := chain{prefixLayer{prefix: "app.", next: env}, file}
	region, _ := c.lookup("region")
	zone, _ := c.lookup("zone")
	missing, ok := c.lookup("rack")
	api.Log(ctx, "region", region)
	api.Log(ctx, "zone", zone)
	api.Log(ctx, "rack", missing, ok)
}

type parseError struct {
	key, value string
}

func (e parseError) Error() string { return "bad value for " + e.key + ": " + e.value }

func intSetting(src map[string]string, key string) (int, error) {
	raw, ok := src[key]
	if !ok {
		return 0, fmt.Errorf("%s: %w", key, io.EOF)
	}
	n, err := strconv.Atoi(raw)
	if err != nil {
		return 0, parseError{key: key, value: raw}
	}
	return n, nil
}

func TTypedSettingErrors() {
	ctx := context.Background()
	src := map[string]string{"workers": api.Remote(),
		"depth": "4", "name": api.Remote()}
	_, err := intSetting(src, "workers")
	var pe parseError
	if errors.As(err, &pe) {
		api.Log(ctx, "workers", pe)
	}
	d, err := intSetting(src, "depth")
	api.Log(ctx, "depth", d, err)
	_, err = intSetting(src, "limit")
	api.Log(ctx, "limit", err, errors.Is(err, io.EOF))
}

func TLoadOnceFromReader() {
	ctx := context.Background()
	payload := `{"Owner":"` + api.Remote() + `","Endpoint":"local"}`
	other := api.Remote()
	var once sync.Once
	var cfg Config
	var loadErr error
	load := func(body string) {
		once.Do(func() {
			loadErr = json.NewDecoder(strings.NewReader(body)).Decode(&cfg)
		})
	}
	load(payload)
	load(`{"Owner":"` + other + `"}`)
	api.Log(ctx, "load status", loadErr)
	api.Log(ctx, "owner", cfg.Owner)
	api.Log(ctx, "endpoint", cfg.Endpoint)
}
