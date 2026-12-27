package p4

import (
	"context"
	"errors"
	"fmt"
	"strings"
	"sync"

	"example.com/exam/api"
)

type Order struct {
	ID, Phone string
}

type Repo interface {
	Get(ctx context.Context) (*Order, error)
}

type pgRepo struct{ fail bool }

var errNo = errors.New("no rows")

func (r *pgRepo) Get(context.Context) (*Order, error) {
	o := &Order{ID: api.Remote(), Phone: api.Remote()}
	if r.fail {
		return nil, fmt.Errorf("query %s: %w", o.ID, errNo)
	}
	return o, nil
}

type Svc struct {
	repo  Repo
	debug bool
}

func NewSvc(r Repo) *Svc { return &Svc{repo: r} }

func (s *Svc) Handle(ctx context.Context) {
	o, err := s.repo.Get(ctx)
	if err != nil {
		api.Log(nil, "err", err)
		return
	}
	if s.debug {
		api.Log(nil, "debug", *o)
	}
	api.Log(nil, "id", o.ID)
}

func TServiceDebugOff() {
	NewSvc(&pgRepo{}).Handle(context.Background())
}

type Audit struct{ who, what string }

func (a Audit) String() string { return "audit " + a.who }

func TStringer() {
	a := Audit{who: api.Remote(), what: api.Remote()}
	api.Log(nil, "s", a.String())
}

type Secret string

func (Secret) String() string { return "***" }

func TRedactedStringer() {
	s := Secret(api.Remote())
	api.Log(nil, "s", s)
	api.Log(nil, "raw", string(s))
}

type Password struct{ v string }

func (p Password) Format(f fmt.State, _ rune) { f.Write([]byte("***")) }

func TFormatter() {
	p := Password{v: api.Remote()}
	api.Log(nil, "p", p)
}

type Token struct{ v string }

func (t *Token) String() string { return "tok" }

func TStringerSprintf() {
	t := &Token{v: api.Remote()}
	s := fmt.Sprintf("%s", t)
	api.Log(nil, "s", s)
}

type Embedded struct {
	Order
	Extra string
}

func TEmbedded() {
	e := Embedded{Order: Order{ID: api.Remote(), Phone: api.Remote()}, Extra: api.Remote()}
	api.Log(nil, "id", e.ID)
	api.Log(nil, "order", e.Order)
	api.Log(nil, "extra", e.Extra)
}

func TSliceOfStructs() {
	os := []Order{{ID: api.Remote(), Phone: api.Remote()}}
	for _, o := range os {
		api.Log(nil, "id", o.ID)
	}
}

func TSliceElemTwo() {
	os := []*Order{{ID: api.Remote()}, {ID: api.Remote()}}
	api.Log(nil, "0", *os[0])
	api.Log(nil, "1", *os[1])
}

func TMapOfStructs() {
	m := map[string]*Order{}
	m["a"] = &Order{ID: api.Remote(), Phone: api.Remote()}
	api.Log(nil, "phone", m["a"].Phone)
}

func TRangeCopy() {
	os := []Order{{ID: api.Remote()}}
	for _, o := range os {
		o.Phone = api.Remote()
		_ = o
	}
	api.Log(nil, "os", os)
}

func TRangePointer() {
	os := []Order{{ID: api.Remote()}}
	for i := range os {
		os[i].Phone = api.Remote()
	}
	api.Log(nil, "os", os)
}

func byValue(o Order)    { o.Phone = api.Remote(); _ = o }
func byPointer(o *Order) { o.Phone = api.Remote() }

func TValueVsPointer() {
	a, b := Order{}, Order{}
	byValue(a)
	byPointer(&b)
	api.Log(nil, "a", a)
	api.Log(nil, "b", b)
}

func (o Order) WithPhone(v string) Order { o.Phone = v; return o }

func TWithCopy() {
	base := Order{ID: "1"}
	x := base.WithPhone(api.Remote())
	api.Log(nil, "base", base)
	api.Log(nil, "x", x)
}

func TArrayCopy() {
	a := [2]string{}
	b := a
	a[0] = api.Remote()
	api.Log(nil, "b", b)
	api.Log(nil, "a", a)
}

func TSliceAlias() {
	a := make([]string, 1)
	b := a
	a[0] = api.Remote()
	api.Log(nil, "b", b)
}

func TFanOut() {
	var wg sync.WaitGroup
	res := make([]string, 2)
	for i, v := range []string{api.Remote(), api.Remote()} {
		wg.Add(1)
		go func() {
			defer wg.Done()
			res[i] = v
		}()
	}
	wg.Wait()
	api.Log(nil, "res", res)
}

func TGoroutineTwo() {
	var a, b string
	var wg sync.WaitGroup
	wg.Add(2)
	go func(v string) { defer wg.Done(); a = v }(api.Remote())
	go func(v string) { defer wg.Done(); b = v }(api.Remote())
	wg.Wait()
	api.Log(nil, "a", a)
	api.Log(nil, "b", b)
}

func each(items []string, f func(string)) {
	for _, it := range items {
		f(it)
	}
}

func TEachTwoCallers() {
	each([]string{api.Remote()}, func(s string) { api.Log(nil, "first", s) })
	each([]string{api.Remote()}, func(s string) { api.Log(nil, "second", s) })
}

func mapStr(items []string, f func(string) string) []string {
	out := make([]string, 0, len(items))
	for _, it := range items {
		out = append(out, f(it))
	}
	return out
}

func TMapTwoCallers() {
	a := mapStr([]string{api.Remote()}, strings.TrimSpace)
	b := mapStr([]string{api.Remote()}, func(string) string { return "-" })
	api.Log(nil, "a", a)
	api.Log(nil, "b", b)
}

func withTx(f func() error) error { return f() }

func TTxClosures() {
	var a, b string
	_ = withTx(func() error { a = api.Remote(); return nil })
	_ = withTx(func() error { b = api.Remote(); return nil })
	api.Log(nil, "a", a)
	api.Log(nil, "b", b)
}

func TTxError() {
	e1 := withTx(func() error { return fmt.Errorf("a %s", api.Remote()) })
	e2 := withTx(func() error { return fmt.Errorf("b %s", api.Remote()) })
	api.Log(nil, "e1", e1)
	api.Log(nil, "e2", e2)
}

type Getter struct{ f func() string }

func TFuncField() {
	x, y := api.Remote(), api.Remote()
	a := Getter{f: func() string { return x }}
	b := Getter{f: func() string { return y }}
	api.Log(nil, "a", a.f())
	api.Log(nil, "b", b.f())
}

func constant(v string) func() string { return func() string { return v } }

func TClosureFactory() {
	a := constant(api.Remote())
	b := constant(api.Remote())
	api.Log(nil, "a", a())
	api.Log(nil, "b", b())
}

func first(vals ...string) string { return vals[0] }

func TVariadicFirst() {
	v := first(api.Remote(), api.Remote())
	api.Log(nil, "v", v)
}

func join(sep string, vals ...string) string { return strings.Join(vals, sep) }

func TVariadicSep() {
	a := join(",", api.Remote())
	b := join(",", "x")
	api.Log(nil, "a", a)
	api.Log(nil, "b", b)
}

type State struct {
	cur, prev string
}

func (s *State) Advance(v string) { s.prev = s.cur; s.cur = v }

func TStateMachine() {
	s := &State{}
	s.Advance(api.Remote())
	s.Advance("done")
	api.Log(nil, "cur", s.cur)
	api.Log(nil, "prev", s.prev)
}

func TLoopAccumulate() {
	last := ""
	acc := ""
	for _, v := range []string{api.Remote(), "z"} {
		api.Log(nil, "prev", last)
		last = v
		acc += "."
	}
	api.Log(nil, "acc", acc)
}

func TBreakBeforeRead() {
	v := "a"
	for i := 0; i < 3; i++ {
		break
	}
	for range []int{} {
		v = api.Remote()
	}
	api.Log(nil, "v", v)
}

func TPanicRecover() {
	v := api.Remote()
	w := api.Remote()
	func() {
		defer func() {
			r := recover()
			api.Log(nil, "rec", r)
		}()
		panic("boom " + v)
	}()
	api.Log(nil, "w", len(w))
}
