package meth

import (
	"sync"

	"example.com/exam/api"
)

type user struct {
	name, email string
}

func (u user) Name() string           { return u.name }
func (u user) WithName(n string) user { u.name = n; return u }
func (u user) setNameVal(n string)    { u.name = n; _ = u }
func (u *user) SetName(n string)      { u.name = n }

func T_methodValueBound() {
	u := user{name: api.Remote()}
	f := u.Name
	u.name = "clean"
	api.Log(nil, "bound", f())
	api.Log(nil, "now", u.Name())
}

func T_methodValuePtr() {
	u := &user{name: "clean"}
	set := u.SetName
	set(api.Remote())
	api.Log(nil, "name", u.name)
	api.Log(nil, "email", u.email)
}

func T_methodExpr() {
	u := user{email: api.Remote(), name: "n"}
	get := user.Name
	api.Log(nil, "name", get(u))
}

func T_methodExprPtr() {
	u := &user{}
	set := (*user).SetName
	set(u, api.Remote())
	api.Log(nil, "u", *u)
}

func T_valueReceiverNoWrite() {
	u := user{name: "clean"}
	u.setNameVal(api.Remote())
	api.Log(nil, "u", u)
}

func T_valueReceiverReturnsCopy() {
	u := user{name: "clean"}
	v := u.WithName(api.Remote())
	api.Log(nil, "u", u)
	api.Log(nil, "v", v)
}

func T_builderChain() {
	u := user{}.WithName(api.Remote()).WithName("final")
	api.Log(nil, "u", u)
}

type base struct{ id string }

func (b *base) SetID(s string) { b.id = s }
func (b base) ID() string      { return b.id }

type order struct {
	base
	note string
}

func T_embeddedPromoted() {
	o := &order{note: "n"}
	o.SetID(api.Remote())
	api.Log(nil, "id", o.ID())
	api.Log(nil, "field", o.base.id)
	api.Log(nil, "note", o.note)
}

type shadow struct {
	base
	id string
}

func T_embeddedShadowedField() {
	s := shadow{base: base{id: api.Remote()}, id: "outer"}
	api.Log(nil, "outer", s.id)
	api.Log(nil, "inner", s.ID())
}

type override struct{ base }

func (o override) ID() string { return "fixed" }

func T_embeddedOverride() {
	o := override{base{id: api.Remote()}}
	api.Log(nil, "own", o.ID())
	api.Log(nil, "base", o.base.ID())
}

type ptrEmbed struct{ *base }

func T_embeddedPointer() {
	b := &base{}
	a := ptrEmbed{b}
	c := a
	c.SetID(api.Remote())
	api.Log(nil, "a", a.ID())
	api.Log(nil, "b", b.id)
}

type Namer interface{ Name() string }
type named struct {
	Namer
	extra string
}

func T_embeddedInterface() {
	n := named{Namer: user{name: api.Remote()}, extra: "e"}
	api.Log(nil, "name", n.Name())
	api.Log(nil, "extra", n.extra)
}

type counter struct {
	mu   sync.Mutex
	last string
}

func (c *counter) set(s string) {
	c.mu.Lock()
	defer c.mu.Unlock()
	c.last = s
}

func (c *counter) get() string {
	c.mu.Lock()
	defer c.mu.Unlock()
	return c.last
}

func T_mutexGuarded() {
	a, b := &counter{}, &counter{}
	a.set(api.Remote())
	b.set("clean")
	api.Log(nil, "a", a.get())
	api.Log(nil, "b", b.get())
}

type svc struct {
	once sync.Once
	cfg  string
}

func (s *svc) load() { s.cfg = api.Remote() }

func T_onceMethodValue() {
	s := &svc{cfg: "none"}
	s.once.Do(s.load)
	api.Log(nil, "cfg", s.cfg)
}

func T_onceClosure() {
	var once sync.Once
	var v string
	once.Do(func() { v = api.Remote() })
	once.Do(func() { v = "second" })
	api.Log(nil, "v", v)
}

func T_onceValue() {
	get := sync.OnceValue(func() string { return api.Remote() })
	api.Log(nil, "v", get())
}

type list struct{ items []string }

func (l *list) Add(s string) *list { l.items = append(l.items, s); return l }

func T_fluentPointer() {
	l := &list{}
	l.Add("a").Add(api.Remote()).Add("b")
	api.Log(nil, "items", l.items)
}

type tree struct {
	val         string
	left, right *tree
}

func (t *tree) collect() string {
	if t == nil {
		return ""
	}
	return t.left.collect() + t.val + t.right.collect()
}

func T_recursiveMethod() {
	t := &tree{val: "root", left: &tree{val: api.Remote()}}
	api.Log(nil, "all", t.collect())
}

type temp float64
type ids []string

func (i ids) First() string { return i[0] }

func T_namedSliceMethod() {
	i := ids{api.Remote(), "b"}
	api.Log(nil, "first", i.First())
}
