package p3

import (
	"bytes"
	"errors"
	"fmt"
	"strconv"
	"strings"
	"sync"

	"example.com/exam/api"
)

type Req struct {
	ID   string `json:"id"`
	Card string `json:"-"`
	Meta *Meta  `json:"meta"`
}
type Meta struct {
	Trace string `json:"trace"`
	Agent string `json:"agent"`
}

func newReq() *Req {
	return &Req{ID: api.Remote(), Card: api.Remote(), Meta: &Meta{Trace: api.Remote(), Agent: api.Remote()}}
}

func TNestedFields() {
	r := newReq()
	api.Log(nil, "trace", r.Meta.Trace)
	api.Log(nil, "agent", r.Meta.Agent)
}

func TNestedPointer() {
	r := newReq()
	api.Log(nil, "meta", *r.Meta)
	api.Log(nil, "id", r.ID)
}

type Public struct {
	ID    string
	Trace string
}

func toPublic(r *Req) *Public { return &Public{ID: r.ID, Trace: r.Meta.Trace} }

func TMapper() {
	p := toPublic(newReq())
	api.Log(nil, "p", *p)
}

func TMapperSlice() {
	rs := []*Req{newReq()}
	var ids []string
	for _, r := range rs {
		ids = append(ids, r.ID)
	}
	api.Log(nil, "ids", ids)
}

func scrub(r *Req) { r.Card = "" }

func TScrubInHelper() {
	r := &Req{ID: api.Remote(), Card: api.Remote()}
	api.Log(nil, "before", r.Card)
	scrub(r)
	api.Log(nil, "after", *r)
}

func scrubCopy(r Req) Req {
	r.Card = ""
	return r
}

func TScrubCopy() {
	r := Req{ID: api.Remote(), Card: api.Remote()}
	c := scrubCopy(r)
	api.Log(nil, "copy", c)
	api.Log(nil, "orig", r)
}

func fill(dst *Meta, v string) { dst.Trace = v }

func TOutParam() {
	a, b := &Meta{}, &Meta{}
	fill(a, api.Remote())
	fill(b, api.Remote())
	api.Log(nil, "a", *a)
	api.Log(nil, "b", *b)
}

func (m *Meta) SetAgent(v string) *Meta { m.Agent = v; return m }
func (m *Meta) SetTrace(v string) *Meta { m.Trace = v; return m }

func TFluent() {
	m := (&Meta{}).SetAgent(api.Remote()).SetTrace(api.Remote())
	api.Log(nil, "agent", m.Agent)
	api.Log(nil, "trace", m.Trace)
}

type NotFound struct{ Key string }

func (e *NotFound) Error() string { return "not found: " + e.Key }

var ErrDenied = errors.New("denied")

func find(k string) error { return &NotFound{Key: k} }
func deny(k string) error {
	if k != "" {
		return ErrDenied
	}
	return fmt.Errorf("x %s", k)
}

func TErrorsAs() {
	err := fmt.Errorf("wrap: %w", find(api.Remote()))
	var nf *NotFound
	if errors.As(err, &nf) {
		api.Log(nil, "key", nf.Key)
	}
	api.Log(nil, "is", errors.Is(err, ErrDenied))
}

func TTypeSwitch() {
	show := func(x any) string {
		switch v := x.(type) {
		case string:
			return v
		case *Meta:
			return v.Agent
		}
		return ""
	}
	m := &Meta{Trace: api.Remote(), Agent: "a"}
	api.Log(nil, "m", show(m))
	api.Log(nil, "s", show(api.Remote()))
}

type Event interface{ Describe() string }
type Created struct{ Name string }
type Deleted struct{ Name string }

func (c Created) Describe() string { return "created " + c.Name }
func (d Deleted) Describe() string { return "deleted" }

func describe(e Event) string { return e.Describe() }

func TIfaceTwoTypes() {
	a := describe(Created{Name: api.Remote()})
	b := describe(Deleted{Name: api.Remote()})
	api.Log(nil, "a", a)
	api.Log(nil, "b", b)
}

type Cache struct {
	mu sync.Mutex
	m  map[string]string
}

func NewCache() *Cache { return &Cache{m: map[string]string{}} }
func (c *Cache) Put(k, v string) {
	c.mu.Lock()
	defer c.mu.Unlock()
	c.m[k] = v
}
func (c *Cache) Get(k string) string {
	c.mu.Lock()
	defer c.mu.Unlock()
	return c.m[k]
}

func TTwoCaches() {
	users, tokens := NewCache(), NewCache()
	users.Put("1", api.Remote())
	tokens.Put("1", api.Remote())
	api.Log(nil, "u", users.Get("1"))
	api.Log(nil, "t", tokens.Get("1"))
}

func TOneCacheTwoKeys() {
	c := NewCache()
	c.Put("name", api.Remote())
	c.Put("pass", api.Remote())
	api.Log(nil, "name", c.Get("name"))
}

func TSyncMap() {
	var a, b sync.Map
	a.Store("k", api.Remote())
	b.Store("k", api.Remote())
	v, _ := a.Load("k")
	api.Log(nil, "v", v)
}

func TDeferOrder() {
	v := "start"
	func() {
		defer func() { api.Log(nil, "deferred", v) }()
		api.Log(nil, "body", v)
		v = api.Remote()
	}()
}

func TDeferArgs() {
	v := "start"
	func() {
		defer api.Log(nil, "deferred-arg", v)
		v = api.Remote()
		api.Log(nil, "body", v)
	}()
}

func named() (out string) {
	defer func() { out = "overridden" }()
	return api.Remote()
}

func TNamedResult() {
	api.Log(nil, "named", named())
}

func TAtoi() {
	v := api.Remote()
	n, err := strconv.Atoi("42")
	q := strconv.Quote(v)
	api.Log(nil, "n", n, err)
	api.Log(nil, "q", q)
}

func TBufferReset() {
	var buf bytes.Buffer
	buf.WriteString(api.Remote())
	api.Log(nil, "first", buf.String())
	buf.Reset()
	buf.WriteString("clean")
	api.Log(nil, "second", buf.String())
}

func TTrimConst() {
	v := api.Remote()
	p := strings.TrimPrefix("Bearer abc", "Bearer ")
	q := strings.TrimPrefix("Bearer "+v, "Bearer ")
	api.Log(nil, "p", p)
	api.Log(nil, "q", q)
}

func coalesce(a, b string) string {
	if a != "" {
		return a
	}
	return b
}

func TDefault() {
	a := coalesce("set", api.Remote())
	b := coalesce("", api.Remote())
	api.Log(nil, "a", a)
	api.Log(nil, "b", b)
}

func TZeroDefault() {
	var limit string
	if limit == "" {
		limit = "10"
	} else {
		limit = api.Remote()
	}
	api.Log(nil, "limit", limit)
}
