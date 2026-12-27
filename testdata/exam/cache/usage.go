package cache

import (
	"context"
	"strings"
	"sync"

	"example.com/exam/api"
)

func TEviction() {
	c := NewLRU(2)
	c.Put("first", api.Remote())
	c.Put("second", api.Remote())
	c.Put("third", api.Remote())
	v1, ok := c.Get("first")
	api.Log(nil, "evicted", v1, ok)
	v2, _ := c.Get("second")
	v3, _ := c.Get("third")
	api.Log(nil, "kept second", v2)
	api.Log(nil, "kept third", v3)
}

func TOverwriteEntry() {
	c := NewLRU(8)
	c.Put("session", api.Remote())
	c.Put("locale", api.Remote())
	c.Put("session", "expired")
	s, _ := c.Get("session")
	l, _ := c.Get("locale")
	api.Log(nil, "session", s)
	api.Log(nil, "locale", l)
}

type profile struct {
	Name  string
	Phone string
}

func TLoaderCachesFirstAnswer() {
	upstream := map[string]profile{
		"u1": {Name: api.Remote(),
			Phone: api.Remote()},
		"u2": {Name: "bot", Phone: api.Remote()},
	}
	l := NewLoader(func(id string) profile { return upstream[id] })
	p := l.Get("u1")
	api.Log(nil, "u1 name", p.Name)
	api.Log(nil, "u2 name", l.Get("u2").Name)
	upstream["u1"] = profile{Name: "renamed"}
	api.Log(nil, "cached u1", l.Get("u1"))
	l.Invalidate("u1")
	api.Log(nil, "reloaded u1", l.Get("u1"))
}

func TSyncMapSessions() {
	var sessions sync.Map
	sessions.Store("alice", api.Remote())
	sessions.Store("bob", api.Remote())
	actual, loaded := sessions.LoadOrStore("alice", api.Remote())
	api.Log(nil, "alice", actual, loaded)
	carol, _ := sessions.LoadOrStore("carol", api.Remote())
	api.Log(nil, "carol", carol)
	sessions.Delete("bob")
	bob, found := sessions.Load("bob")
	api.Log(nil, "bob", bob, found)
}

type config struct {
	once sync.Once
	dsn  string
}

func (c *config) get(load func() string) string {
	c.once.Do(func() { c.dsn = load() })
	return c.dsn
}

func TOnceFirstWins() {
	var primary, replica config
	a := primary.get(func() string { return api.Remote() })
	b := primary.get(func() string { return api.Remote() })
	r := replica.get(func() string { return "postgres://replica" })
	api.Log(nil, "primary", a)
	api.Log(nil, "primary again", b)
	api.Log(nil, "replica", r)
}

func TOnceValue() {
	secret := api.Remote()
	name := api.Remote()
	loadSecret := sync.OnceValue(func() string { return secret })
	loadName := sync.OnceValues(func() (string, error) { return name, nil })
	n, err := loadName()
	api.Log(nil, "name", n, err)
	_ = loadSecret()
	api.Log(nil, "secret loaded", true)
}

type ctxKey int

const (
	userKey ctxKey = iota
	tokenKey
)

func TContextValues() {
	ctx := context.WithValue(context.Background(), userKey, api.Remote())
	ctx = context.WithValue(ctx, tokenKey, api.Remote())
	user, _ := ctx.Value(userKey).(string)
	api.Log(nil, "request user", user)
	child := context.WithValue(ctx, tokenKey, "service-token")
	tok, _ := child.Value(tokenKey).(string)
	api.Log(nil, "child token", tok)
}

type tiered struct {
	local, shared map[string]string
}

func (t *tiered) lookup(k string) (value, tier string) {
	if v, ok := t.local[k]; ok {
		return v, "local"
	}
	if v, ok := t.shared[k]; ok {
		t.local[k] = v
		return v, "shared"
	}
	return "", "miss"
}

func TTwoTiers() {
	t := &tiered{local: map[string]string{}, shared: map[string]string{"price": api.Remote(),
		"stock": api.Remote()}}
	v, tier := t.lookup("price")
	api.Log(nil, "price lookup", v, tier)
	v, tier = t.lookup("missing")
	api.Log(nil, "missing lookup", v, tier)
	api.Log(nil, "local tier", t.local)
}

type keyed struct{ tenant, id string }

func TStructKeys() {
	m := map[keyed]string{}
	m[keyed{"a", "1"}] = api.Remote()
	m[keyed{"b", "1"}] = api.Remote()
	k := keyed{tenant: strings.ToLower("A"), id: "1"}
	api.Log(nil, "tenant a", m[k])
	labels := map[string]keyed{"owner": {tenant: api.Remote(), id: "7"}}
	api.Log(nil, "owner id", labels["owner"].id)
}

type negative struct {
	found bool
	value string
}

type memo struct {
	mu    sync.RWMutex
	seen  map[string]negative
	calls int
}

func (m *memo) resolve(host string, f func(string) (string, bool)) negative {
	m.mu.RLock()
	n, ok := m.seen[host]
	m.mu.RUnlock()
	if ok {
		return n
	}
	v, found := f(host)
	m.mu.Lock()
	defer m.mu.Unlock()
	m.calls++
	m.seen[host] = negative{found: found, value: v}
	return m.seen[host]
}

func TNegativeCaching() {
	m := &memo{seen: map[string]negative{}}
	table := map[string]string{"db": api.Remote(),
		"mq": api.Remote()}
	f := func(h string) (string, bool) {
		v, ok := table[h]
		return v, ok
	}
	api.Log(nil, "db", m.resolve("db", f).value)
	api.Log(nil, "nope", m.resolve("nope", f))
	api.Log(nil, "calls", m.calls)
}
