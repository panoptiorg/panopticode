package iface

import (
	"strings"

	"example.com/exam/api"
)

type Store interface {
	Put(string)
	Get() string
}

type mem struct{ v string }

func (m *mem) Put(s string) { m.v = s }
func (m *mem) Get() string  { return m.v }

type null struct{}

func (null) Put(string)  {}
func (null) Get() string { return "" }

type upper struct{ inner Store }

func (u upper) Put(s string) { u.inner.Put("[" + s + "]") }
func (u upper) Get() string  { return u.inner.Get() }

func use(s Store, v string) string {
	s.Put(v)
	return s.Get()
}

func T_callerFixesType() {
	a := use(&mem{}, api.Remote())
	b := use(null{}, api.Remote())
	api.Log(nil, "a", a)
	api.Log(nil, "b", b)
}

func T_twoMems() {
	x, y := &mem{}, &mem{}
	x.Put(api.Remote())
	y.Put("clean")
	api.Log(nil, "x", x.Get())
	api.Log(nil, "y", y.Get())
}

func T_decorator() {
	m := &mem{}
	var s Store = upper{inner: m}
	s.Put(api.Remote())
	api.Log(nil, "m", m.v)
}

func T_decoratorNull() {
	var s Store = upper{inner: null{}}
	s.Put(api.Remote())
	api.Log(nil, "g", s.Get())
}

type Fmt interface{ Format(string) string }
type plain struct{}
type redact struct{}
type prefix struct{ p string }

func (plain) Format(s string) string    { return s }
func (redact) Format(string) string     { return "***" }
func (p prefix) Format(s string) string { return p.p + s }

func T_redactor() {
	var f Fmt = redact{}
	var g Fmt = plain{}
	api.Log(nil, "redacted", f.Format(api.Remote()))
	api.Log(nil, "plain", g.Format(api.Remote()))
}

func T_sliceOfImpls() {
	out := api.Remote()
	for _, f := range []Fmt{plain{}, prefix{p: "p:"}} {
		out = f.Format(out)
	}
	api.Log(nil, "out", out)
}

func newFmt(kind string) Fmt {
	switch kind {
	case "redact":
		return redact{}
	default:
		return plain{}
	}
}

func T_factory() {
	a := newFmt("redact").Format(api.Remote())
	b := newFmt("plain").Format(api.Remote())
	api.Log(nil, "a", a)
	api.Log(nil, "b", b)
}

type handler struct {
	f     Fmt
	audit Fmt
}

func (h *handler) run(s string) (string, string) { return h.f.Format(s), h.audit.Format(s) }

func T_injected() {
	h := &handler{f: plain{}, audit: redact{}}
	shown, audited := h.run(api.Remote())
	api.Log(nil, "shown", shown)
	api.Log(nil, "audited", audited)
}

type Shape interface{ Label() string }
type circle struct{ name string }
type square struct{ side string }

func (c circle) Label() string { return c.name }
func (s square) Label() string { return "sq" }

func T_mixedSlice() {
	shapes := []Shape{square{side: api.Remote()}, circle{name: api.Remote()}}
	api.Log(nil, "s0", shapes[0].Label())
	api.Log(nil, "s1", shapes[1].Label())
}

func T_typeSwitch() {
	describe := func(v any) string {
		switch t := v.(type) {
		case circle:
			return "circle " + t.name
		case square:
			return "square"
		case string:
			return t
		default:
			return ""
		}
	}
	api.Log(nil, "c", describe(circle{name: api.Remote()}))
	api.Log(nil, "s", describe(square{side: api.Remote()}))
	api.Log(nil, "str", describe(api.Remote()))
	api.Log(nil, "int", describe(7))
}

func T_typeAssert() {
	var v any = square{side: api.Remote()}
	if c, ok := v.(circle); ok {
		api.Log(nil, "c", c)
	}
	s, ok := v.(square)
	api.Log(nil, "s", s.side)
	api.Log(nil, "ok", ok)
}

func T_assertFailsZero() {
	var v any = api.Remote()
	n, _ := v.(int)
	s, _ := v.(string)
	api.Log(nil, "n", n)
	api.Log(nil, "s", s)
}

type labeler interface{ Label() string }

func T_assertInterface() {
	var v any = circle{name: api.Remote()}
	if l, ok := v.(labeler); ok {
		api.Log(nil, "l", l.Label())
	}
}

type Visitor interface {
	visitLeaf(*leaf)
	visitPair(*pair)
}
type node interface{ accept(Visitor) }
type leaf struct{ s string }
type pair struct{ l, r node }

func (l *leaf) accept(v Visitor) { v.visitLeaf(l) }
func (p *pair) accept(v Visitor) { v.visitPair(p) }

type printer struct{ b strings.Builder }

func (p *printer) visitLeaf(l *leaf) { p.b.WriteString(l.s) }
func (p *printer) visitPair(x *pair) {
	x.l.accept(p)
	x.r.accept(p)
}

func T_visitor() {
	p := &printer{}
	tree := &pair{l: &leaf{s: "a"}, r: &leaf{s: api.Remote()}}
	tree.accept(p)
	api.Log(nil, "p", p.b.String())
}

type stringer struct{ s string }

func (s stringer) String() string { return "stringer(" + s.s + ")" }

type hidden struct{ secret string }

func (h hidden) String() string { return "hidden" }

func T_stringerInPrint() {
	a := stringer{s: api.Remote()}
	b := hidden{secret: api.Remote()}
	api.Log(nil, "a", a.String())
	api.Log(nil, "b", b.String())
}

func T_stringerImplicit() {
	b := hidden{secret: api.Remote()}
	api.Log(nil, "b", b)
}

type state struct{ cur step }
type step interface{ next() (step, string) }
type s1 struct{ in string }
type s2 struct{ acc string }

func (a s1) next() (step, string) { return s2{acc: a.in}, "" }
func (b s2) next() (step, string) { return nil, b.acc }

func T_stateMachine() {
	st := state{cur: s1{in: api.Remote()}}
	out := ""
	for st.cur != nil {
		st.cur, out = st.cur.next()
	}
	api.Log(nil, "out", out)
}
