package sm

import (
	"errors"
	"fmt"
	"sort"
	"strings"

	"example.com/exam/api"
)

type State int

const (
	Created State = iota
	Paid
	Shipped
)

type Order struct {
	State                State
	Buyer, Card, Address string
	Track, Memo          string
	History              []string
}

type transition struct {
	from, to State
	action   func(*Order)
}

var table = map[string]transition{
	"pay":  {Created, Paid, func(o *Order) { api.Log(nil, "paying", o.Card) }},
	"ship": {Paid, Shipped, func(o *Order) { api.Log(nil, "ship to", o.Address) }},
}

func fire(o *Order, ev string) error {
	t, ok := table[ev]
	if !ok || t.from != o.State {
		return fmt.Errorf("bad event %s for %s", ev, o.Buyer)
	}
	t.action(o)
	o.State = t.to
	o.History = append(o.History, ev)
	return nil
}

func TTableOne() {
	o := &Order{
		Card:    api.Remote(),
		Address: api.Remote(),
	}
	if err := fire(o, "pay"); err != nil {
		api.Log(nil, "e", err)
	}
	api.Log(nil, "hist", o.History)
}

func TTableBadEvent() {
	o := &Order{
		Buyer: api.Remote(),
		Card:  api.Remote(),
	}
	err := fire(o, "refund")
	api.Log(nil, "e", err)
}

type handler interface{ Handle(o *Order) string }
type payH struct{}
type shipH struct{}

func (payH) Handle(o *Order) string  { return "paid by " + o.Card }
func (shipH) Handle(o *Order) string { return "to " + o.Address }

var handlers = map[string]handler{"pay": payH{}, "ship": shipH{}}

func TIfaceRegistry() {
	o := &Order{
		Card:    api.Remote(),
		Address: api.Remote(),
	}
	api.Log(nil, "r", handlers["ship"].Handle(o))
}

var commands = map[string]func(args []string) string{
	"greet": func(a []string) string { return "hi " + a[0] },
	"count": func(a []string) string { return fmt.Sprint(len(a)) },
}

func TCommandMap() {
	a := commands["greet"]([]string{api.Remote()})
	b := commands["count"]([]string{api.Remote()})
	api.Log(nil, "a", a)
	api.Log(nil, "b", b)
}

type registry struct{ m map[string]func(string) }

func (r *registry) On(k string, f func(string)) { r.m[k] = f }
func (r *registry) Do(k, v string) {
	if f := r.m[k]; f != nil {
		f(v)
	}
}

func TRegistryByKey() {
	r := &registry{m: map[string]func(string){}}
	r.On("a", func(s string) { api.Log(nil, "a", s) })
	r.On("b", func(s string) { api.Log(nil, "b", s) })
	r.Do("a", api.Remote())
	r.Do("b", api.Remote())
}

type Rule struct {
	Name string
	When func(*Order) bool
	Then func(*Order)
}

func apply(rules []Rule, o *Order) {
	for _, r := range rules {
		if r.When(o) {
			r.Then(o)
		}
	}
}

func TRules() {
	rules := []Rule{
		{"memo", func(o *Order) bool { return o.State == Created }, func(o *Order) { o.Memo = "new " + o.Buyer }},
		{"never", func(o *Order) bool { return false }, func(o *Order) { api.Log(nil, "never", o.Card) }},
	}
	o := &Order{
		Buyer: api.Remote(),
		Card:  api.Remote(),
	}
	apply(rules, o)
	api.Log(nil, "memo", o.Memo)
}

type step interface {
	Run(*state) error
}
type state struct {
	raw, user, pass, out string
	trail                []string
}
type parse struct{}
type mask struct{}
type render struct{}

func (parse) Run(s *state) error {
	u, p, ok := strings.Cut(s.raw, "|")
	if !ok {
		return errors.New("no colon")
	}
	s.user, s.pass = u, p
	return nil
}
func (mask) Run(s *state) error { s.pass = "****"; return nil }
func (render) Run(s *state) error {
	s.out = s.user + "/" + s.pass
	return nil
}

func run(s *state, steps ...step) error {
	for _, st := range steps {
		if err := st.Run(s); err != nil {
			return fmt.Errorf("step %T: %w", st, err)
		}
		s.trail = append(s.trail, fmt.Sprintf("%T", st))
	}
	return nil
}

func TPipelineMask() {
	user := api.Remote()
	pass := api.Remote()
	s := &state{raw: "x:y"}
	s.user = user
	s.pass = pass
	run(s, mask{}, render{})
	api.Log(nil, "out", s.out)
	api.Log(nil, "trail", s.trail)
}

func TPipelineParse() {
	s := &state{raw: api.Remote() + "|pw"}
	run(s, parse{}, render{})
	api.Log(nil, "out", s.out)
	api.Log(nil, "pass", s.pass)
}

func TPipelineErr() {
	s := &state{raw: api.Remote()}
	err := run(s, parse{}, render{})
	api.Log(nil, "err", err)
	api.Log(nil, "out", s.out)
}

type stage func(state) state

func TPipelineValue() {
	stages := []stage{
		func(s state) state { s.user = s.raw; return s },
		func(s state) state { s.raw = ""; return s },
		func(s state) state { s.out = "u=" + s.user; return s },
	}
	s := state{raw: api.Remote()}
	for _, f := range stages {
		s = f(s)
	}
	api.Log(nil, "out", s.out)
	api.Log(nil, "raw", s.raw)
}

type Strategy int

const (
	Plain Strategy = iota
	Hashed
	Full
)

func format(st Strategy, name, secret string) string {
	switch st {
	case Plain:
		return name
	case Hashed:
		return fmt.Sprintf("%s:%d", name, len(secret))
	case Full:
		return name + secret
	}
	return ""
}

func TStrategySwitch() {
	n := api.Remote()
	s := api.Remote()
	api.Log(nil, "p", format(Plain, n, s))
}

func TStrategyHashed() {
	n := api.Remote()
	s := api.Remote()
	api.Log(nil, "h", format(Hashed, n, s))
}

var formatters = [...]func(string, string) string{
	Plain:  func(a, _ string) string { return a },
	Hashed: func(_, b string) string { return b },
}

func TStrategyArray() {
	a := api.Remote()
	b := api.Remote()
	api.Log(nil, "r", formatters[Plain](a, b))
}

type channel interface{ addr(o *Order) string }
type mailCh struct{}
type phoneCh struct{}

func (mailCh) addr(o *Order) string  { return o.Buyer }
func (phoneCh) addr(o *Order) string { return o.Address }

func pick(kind string) channel {
	switch kind {
	case "mail":
		return mailCh{}
	default:
		return phoneCh{}
	}
}

func TFactory() {
	o := &Order{
		Buyer:   api.Remote(),
		Address: api.Remote(),
	}
	api.Log(nil, "to", pick("mail").addr(o))
}

func (s State) String() string {
	switch s {
	case Created:
		return "created"
	case Paid:
		return "paid"
	}
	return "?"
}

func TStateString() {
	o := &Order{State: Paid, Buyer: api.Remote()}
	api.Log(nil, "s", o.State)
	api.Log(nil, "s2", o.State.String()+" "+o.Buyer)
}

func TGuardedTransition() {
	o := &Order{State: Created}
	o.Memo = api.Remote()
	if o.State == Shipped {
		api.Log(nil, "shipped", o.Memo)
	}
	o.State = Paid
	if o.State == Paid {
		api.Log(nil, "paid", o.Memo)
	}
}

type machine struct {
	cur   string
	edges map[string]map[string]string
	log   []string
}

func (m *machine) send(ev, note string) {
	next, ok := m.edges[m.cur][ev]
	if !ok {
		api.Log(nil, "reject", ev)
		return
	}
	m.log = append(m.log, note)
	m.cur = next
}

func TMachine() {
	m := &machine{cur: "idle", edges: map[string]map[string]string{"idle": {"go": "busy"}}}
	m.send("go", api.Remote())
	api.Log(nil, "cur", m.cur)
	api.Log(nil, "log", m.log)
}

type stateFn func(*lexer) stateFn
type lexer struct {
	in   []string
	keys []string
	vals []string
}

func lexKey(l *lexer) stateFn {
	if len(l.in) == 0 {
		return nil
	}
	l.keys = append(l.keys, l.in[0])
	l.in = l.in[1:]
	return lexVal
}
func lexVal(l *lexer) stateFn {
	l.vals = append(l.vals, l.in[0])
	l.in = l.in[1:]
	return lexKey
}

func TStateFn() {
	l := &lexer{in: []string{"k", api.Remote()}}
	for s := stateFn(lexKey); s != nil; s = s(l) {
	}
	api.Log(nil, "vals", l.vals)
	api.Log(nil, "keys", l.keys)
}

type Visitor interface {
	Lit(string)
	Ref(string)
}
type Node interface{ Accept(Visitor) }
type Lit struct{ V string }
type Ref struct{ Name string }

func (l Lit) Accept(v Visitor) { v.Lit(l.V) }
func (r Ref) Accept(v Visitor) { v.Ref(r.Name) }

type printer struct{ lits, refs []string }

func (p *printer) Lit(s string) { p.lits = append(p.lits, s) }
func (p *printer) Ref(s string) { p.refs = append(p.refs, s) }

func TVisitor() {
	p := &printer{}
	for _, n := range []Node{Lit{api.Remote()}, Ref{"x"}} {
		n.Accept(p)
	}
	api.Log(nil, "lits", p.lits)
	api.Log(nil, "refs", p.refs)
}

type byPrio []item
type item struct {
	prio int
	name string
}

func TSortRules() {
	a := api.Remote()
	its := []item{{2, a}, {1, "first"}}
	sort.Slice(its, func(i, j int) bool { return its[i].prio < its[j].prio })
	api.Log(nil, "head", its[0].name)
}

func TTypeSwitch() {
	events := []any{Lit{api.Remote()}, Ref{api.Remote()}}
	for _, e := range events {
		switch ev := e.(type) {
		case Lit:
			api.Log(nil, "lit", ev.V)
		case Ref:
			api.Log(nil, "ref", len(ev.Name))
		}
	}
}
