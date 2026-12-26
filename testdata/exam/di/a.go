package di

import (
	"context"
	"errors"
	"fmt"

	"example.com/exam/api"
	"example.com/exam/di/repo"
	"example.com/exam/di/svc"
)

type Handler struct{ s *svc.Service }

func newHandler() *Handler { return &Handler{s: svc.New(repo.NewMemory())} }

func TRegister() {
	h := newHandler()
	u, err := h.s.Register(context.Background(), "1", api.Remote(), api.Remote())
	if err != nil {
		return
	}
	api.Log(nil, "name", u.Name)
	api.Log(nil, "email", u.Email)
	api.Log(nil, "id", u.ID)
}

func TGetBack() {
	h := newHandler()
	ctx := context.Background()
	h.s.Register(ctx, "1", api.Remote(), api.Remote())
	e, _ := h.s.Email(ctx, "1")
	api.Log(nil, "email", e)
}

func TDecorated() {
	s := svc.New(repo.Logging{Next: repo.NewMemory()})
	s.Register(context.Background(), api.Remote(), api.Remote(), api.Remote())
}

func TNotFound() {
	s := svc.New(repo.Logging{Next: repo.NewMemory()})
	_, err := s.Email(context.Background(), api.Remote())
	api.Log(nil, "err", err)
}

type stub struct {
	u   *repo.User
	err error
}

func (s stub) Get(context.Context, string) (*repo.User, error) { return s.u, s.err }
func (s stub) Save(context.Context, *repo.User) error          { return s.err }

func TStubOK() {
	s := svc.New(stub{u: &repo.User{Email: api.Remote(), Name: api.Remote()}})
	e, err := s.Email(context.Background(), "x")
	api.Log(nil, "r", e, err)
}

func TStubErr() {
	s := svc.New(stub{err: errors.New(api.Remote())})
	e, err := s.Email(context.Background(), api.Remote())
	api.Log(nil, "email", e)
	api.Log(nil, "err", err)
}

func TStubSaveErr() {
	s := svc.New(stub{err: errors.New("down")})
	u, err := s.Register(context.Background(), api.Remote(), api.Remote(), "")
	api.Log(nil, "u", u)
	api.Log(nil, "err", err)
}

type Cache struct {
	repo.Users
	hits map[string]*repo.User
}

func (c *Cache) Get(ctx context.Context, id string) (*repo.User, error) {
	if u, ok := c.hits[id]; ok {
		return u, nil
	}
	u, err := c.Users.Get(ctx, id)
	if err == nil {
		c.hits[id] = u
	}
	return u, err
}

func TCacheEmbed() {
	c := &Cache{Users: repo.NewMemory(), hits: map[string]*repo.User{}}
	ctx := context.Background()
	c.Save(ctx, &repo.User{ID: "a", Name: api.Remote()})
	u, _ := c.Get(ctx, "a")
	api.Log(nil, "name", u.Name)
	api.Log(nil, "email", u.Email)
}

type Notifier interface{ Notify(msg string) string }
type email struct{ from string }
type sms struct{ from string }

func (e email) Notify(m string) string { return "mail " + e.from + " " + m }
func (s sms) Notify(m string) string   { return "sms " + m }

type Alerts struct{ n Notifier }

func TTwoImpl() {
	a := Alerts{n: email{from: api.Remote()}}
	b := Alerts{n: sms{from: api.Remote()}}
	api.Log(nil, "a", a.n.Notify("x"))
	api.Log(nil, "b", b.n.Notify(api.Remote()))
}

type Deps struct {
	Primary, Backup Notifier
}

func TDeps() {
	d := Deps{Primary: sms{}, Backup: email{from: api.Remote()}}
	api.Log(nil, "p", d.Primary.Notify(api.Remote()))
	api.Log(nil, "b", d.Backup.Notify("ping"))
}

type Multi []Notifier

func (m Multi) Notify(s string) string {
	out := ""
	for _, n := range m {
		out += n.Notify(s) + ";"
	}
	return out
}

func TComposite() {
	m := Multi{sms{}, email{from: api.Remote()}}
	api.Log(nil, "all", m.Notify(api.Remote()))
}

type Repo[T any] struct{ items map[string]T }

func NewRepo[T any]() *Repo[T]            { return &Repo[T]{items: map[string]T{}} }
func (r *Repo[T]) Put(k string, v T)      { r.items[k] = v }
func (r *Repo[T]) Get(k string) (T, bool) { v, ok := r.items[k]; return v, ok }

type order struct{ Note, Code string }

func TGenericRepo() {
	orders := NewRepo[order]()
	names := NewRepo[string]()
	orders.Put("1", order{Note: api.Remote(), Code: "c"})
	names.Put("1", api.Remote())
	o, _ := orders.Get("1")
	api.Log(nil, "note", o.Note)
	api.Log(nil, "code", o.Code)
	n, _ := names.Get("1")
	api.Log(nil, "name", n)
}

type Clock interface{ Now() string }
type fixed string

func (f fixed) Now() string { return string(f) }

type Auditor struct {
	clock Clock
	lines []string
}

func (a *Auditor) Record(what string) {
	a.lines = append(a.lines, fmt.Sprintf("%s %s", a.clock.Now(), what))
}

func TAuditClock() {
	a := &Auditor{clock: fixed(api.Remote())}
	a.Record("login")
	a.Record(api.Remote())
	api.Log(nil, "first", a.lines[0])
	api.Log(nil, "all", a.lines)
}

type lazy struct {
	conn *conn
}
type conn struct{ dsn, pass string }

func (l *lazy) get(dsn string) *conn {
	if l.conn == nil {
		l.conn = &conn{dsn: dsn}
	}
	return l.conn
}

func TLazy() {
	l := &lazy{}
	c := l.get(api.Remote())
	d := l.get(api.Remote())
	api.Log(nil, "c", c.dsn)
	api.Log(nil, "d", d.pass)
}
