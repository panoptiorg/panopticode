package opt

import (
	"fmt"
	"strings"
	"sync"
	"time"

	"example.com/exam/api"
)

type Server struct {
	addr, token, name string
	tags              []string
	retries           int
	timeout           time.Duration
}

type Option func(*Server)

func WithAddr(a string) Option  { return func(s *Server) { s.addr = a } }
func WithToken(t string) Option { return func(s *Server) { s.token = t } }
func WithName(n string) Option  { return func(s *Server) { s.name = n } }
func WithTags(t ...string) Option {
	return func(s *Server) { s.tags = append(s.tags, t...) }
}

func New(opts ...Option) *Server {
	s := &Server{addr: ":80", name: "svc"}
	for _, o := range opts {
		o(s)
	}
	return s
}

func TOptions() {
	s := New(WithAddr(api.Remote()), WithToken(api.Remote()))
	api.Log(nil, "addr", s.addr)
	api.Log(nil, "token", s.token)
	api.Log(nil, "name", s.name)
}

func TOptionTags() {
	s := New(WithTags(api.Remote(), "b"), WithName(api.Remote()))
	api.Log(nil, "tags", s.tags)
	api.Log(nil, "addr", s.addr)
}

func TOptionOverride() {
	s := New(WithName(api.Remote()), WithName("fixed"))
	api.Log(nil, "name", s.name)
}

func TOptionSlice() {
	var opts []Option
	opts = append(opts, WithToken(api.Remote()))
	const debug = false
	if debug {
		opts = append(opts, WithAddr(api.Remote()))
	}
	s := New(opts...)
	api.Log(nil, "s", s.token)
	api.Log(nil, "a", s.addr)
}

type IOption interface{ apply(*Server) }
type addrOpt string
type nameOpt string

func (a addrOpt) apply(s *Server) { s.addr = string(a) }
func (n nameOpt) apply(s *Server) { s.name = string(n) }

func NewI(opts ...IOption) Server {
	var s Server
	for _, o := range opts {
		o.apply(&s)
	}
	return s
}

func TInterfaceOptions() {
	s := NewI(addrOpt(api.Remote()), nameOpt(api.Remote()))
	api.Log(nil, "addr", s.addr)
	api.Log(nil, "name", s.name)
	api.Log(nil, "token", s.token)
}

type Query struct {
	table string
	where []string
	args  []any
	limit int
}

func From(t string) *Query { return &Query{table: t} }
func (q *Query) Where(c string, a any) *Query {
	q.where = append(q.where, c)
	q.args = append(q.args, a)
	return q
}
func (q *Query) Limit(n int) *Query { q.limit = n; return q }
func (q *Query) Build() (string, []any) {
	return fmt.Sprintf("select * from %s where %s limit %d", q.table, strings.Join(q.where, " and "), q.limit), q.args
}

func TBuilder() {
	text, args := From("users").Where("name = ?", api.Remote()).Where(api.Remote(), 1).Limit(3).Build()
	api.Log(nil, "text", text)
	api.Log(nil, "args", args...)
}

type Msg struct {
	To, Subject, Body string
}

type MsgBuilder struct{ m Msg }

func (b MsgBuilder) To(s string) MsgBuilder      { b.m.To = s; return b }
func (b MsgBuilder) Subject(s string) MsgBuilder { b.m.Subject = s; return b }
func (b MsgBuilder) Body(s string) MsgBuilder    { b.m.Body = s; return b }
func (b MsgBuilder) Build() Msg                  { return b.m }

func TValueBuilder() {
	m := MsgBuilder{}.To(api.Remote()).Subject("hi").Body(api.Remote()).Build()
	api.Log(nil, "to", m.To)
	api.Log(nil, "subject", m.Subject)
	api.Log(nil, "body", m.Body)
}

func TValueBuilderFork() {
	base := MsgBuilder{}.Subject("s")
	a := base.To(api.Remote()).Build()
	b := base.To("ops").Build()
	api.Log(nil, "a", a.To)
	api.Log(nil, "b", b.To)
}

func TStringsBuilder() {
	var sb, other strings.Builder
	sb.WriteString("user=")
	sb.WriteString(api.Remote())
	fmt.Fprintf(&other, "id=%s", api.Remote())
	api.Log(nil, "sb", sb.String())
	api.Log(nil, "other", other.String())
}

type Config struct {
	Host, User, Pass string
	Port             int
	Extra            map[string]string
}

func (c Config) withDefaults() Config {
	if c.Host == "" {
		c.Host = "localhost"
	}
	if c.Port == 0 {
		c.Port = 80
	}
	return c
}

func TDefaults() {
	c := Config{User: api.Remote()}.withDefaults()
	api.Log(nil, "host", c.Host)
	api.Log(nil, "user", c.User)
}

func orDefault(v, d string) string {
	if v != "" {
		return v
	}
	return d
}

func TOrDefault() {
	a := orDefault(api.Remote(), "x")
	b := orDefault("y", "z")
	api.Log(nil, "a", a)
	api.Log(nil, "b", b)
}

func TDefaultNotUsed() {
	d := api.Remote()
	v := orDefault("set", d)
	api.Log(nil, "v", v)
}

func (c *Config) merge(o *Config) {
	if o.Host != "" {
		c.Host = o.Host
	}
	if o.User != "" {
		c.User = o.User
	}
	for k, v := range o.Extra {
		c.Extra[k] = v
	}
}

func TMerge() {
	base := &Config{Extra: map[string]string{}}
	over := &Config{Host: api.Remote(), Extra: map[string]string{"k": api.Remote()}}
	base.merge(over)
	api.Log(nil, "host", base.Host)
	api.Log(nil, "user", base.User)
	api.Log(nil, "extra", base.Extra["k"])
}

func (c Config) String() string { return "Config{" + c.Host + "}" }

func TStringerRedacts() {
	c := Config{Host: api.Remote(), Pass: api.Remote()}
	api.Log(nil, "cfg", c)
	api.Log(nil, "ptr", &c)
}

type Secret string

func (Secret) String() string { return "***" }

type creds struct {
	User string
	Key  Secret
}

func TSecretType() {
	k := Secret(api.Remote())
	api.Log(nil, "k", k)
	api.Log(nil, "c", creds{User: api.Remote(), Key: "k"})
	api.Log(nil, "raw", string(k))
}

var (
	once     sync.Once
	instance *Config
)

func get(user string) *Config {
	once.Do(func() { instance = &Config{User: user} })
	return instance
}

func TOnce() {
	a := get(api.Remote())
	b := get(api.Remote())
	api.Log(nil, "a", a.User)
	api.Log(nil, "b", b.User)
}

type Lazy struct {
	once sync.Once
	val  string
	load func() string
}

func (l *Lazy) Value() string {
	l.once.Do(func() { l.val = l.load() })
	return l.val
}

func TLazyLoader() {
	l := &Lazy{load: func() string { return api.Remote() }}
	m := &Lazy{load: func() string { return "const" }}
	api.Log(nil, "l", l.Value())
	api.Log(nil, "m", m.Value())
}

func TOnceValue() {
	secret := api.Remote()
	f := sync.OnceValue(func() string { return "key:" + secret })
	api.Log(nil, "v", f())
}

type Flag int

const (
	FlagNew Flag = 1 << iota
	FlagVerbose
)

type Flags struct{ set Flag }

func (f Flags) Has(x Flag) bool { return f.set&x != 0 }

func TFlagsBits() {
	f := Flags{set: FlagNew}
	v := api.Remote()
	if f.Has(FlagVerbose) {
		api.Log(nil, "verbose", v)
	}
	if f.Has(FlagNew) {
		api.Log(nil, "new", v)
	}
}

var features = map[string]bool{"audit": true, "debug": false}

func TFeatureMap() {
	v := api.Remote()
	if features["debug"] {
		api.Log(nil, "debug", v)
	}
	if features["audit"] {
		api.Log(nil, "audit", "on")
	}
}

type Env struct{ Debug, Trace bool }

var env = Env{Debug: false, Trace: true}

func TFeatureStruct() {
	v := api.Remote()
	if env.Debug {
		api.Log(nil, "d", v)
	}
	if env.Trace {
		api.Log(nil, "t", v)
	}
}
