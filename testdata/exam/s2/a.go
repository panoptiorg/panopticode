package s2

import (
	"fmt"
	"slices"
	"strings"

	"example.com/exam/api"
)

type reg struct{ names map[string]string }

type ref struct {
	id  string
	reg *reg
}

func (r ref) String() string { return r.reg.names[r.id] }

func TStringerLookup() {
	g := &reg{map[string]string{"1": api.Remote()}}
	api.Log(nil, "r", ref{"1", g})
}

var secretName string

type tag struct{}

func (tag) String() string { return secretName }

func TStringerGlobal() {
	secretName = api.Remote()
	api.Log(nil, "r", tag{})
}

type wrapped struct{ load func() string }

func (w wrapped) Error() string { return w.load() }

func TErrorFromFunc() {
	v := api.Remote()
	var err error = wrapped{func() string { return v }}
	api.Log(nil, "e", err)
}

type lazyErr struct{ code int }

var msgs = map[int]string{}

func (e lazyErr) Error() string { return msgs[e.code] }

func TErrorTable() {
	msgs[1] = api.Remote()
	err := error(lazyErr{1})
	api.Log(nil, "e", err)
}

type secret struct{ v string }

func (s secret) Format(f fmt.State, c rune) { fmt.Fprint(f, "***") }

func TFormatter() {
	api.Log(nil, "s", secret{api.Remote()})
}

type path []string

func (p path) String() string { return strings.Join(p, "/") }

func TStringerJoin() {
	p := path{api.Remote(), "b"}
	api.Log(nil, "p", p)
}

type mask string

func (m mask) String() string {
	if len(m) == 0 {
		return ""
	}
	return "****"
}

type acct struct {
	Name string
	Card mask
}

func TNestedStringer() {
	a := acct{Name: "n", Card: mask(api.Remote())}
	api.Log(nil, "a", a)
}

type Named interface{ Name() string }
type u struct{ n, p string }

func (x u) Name() string { return x.n }

func names[T Named](xs []T) (out []string) {
	for _, x := range xs {
		out = append(out, x.Name())
	}
	return
}

func TGenericConstraint() {
	xs := []u{{n: api.Remote(),
		p: api.Remote()}}
	api.Log(nil, "n", names(xs))
}

type Set[T comparable] map[T]struct{}

func (s Set[T]) Add(v T) { s[v] = struct{}{} }
func (s Set[T]) List() []T {
	out := make([]T, 0, len(s))
	for k := range s {
		out = append(out, k)
	}
	slices.SortFunc(out, func(a, b T) int { return strings.Compare(fmt.Sprint(a), fmt.Sprint(b)) })
	return out
}

func TGenericSet() {
	s := Set[string]{}
	s.Add(api.Remote())
	api.Log(nil, "s", s.List())
}

type Result[T any] struct {
	Val T
	Err error
}

func Ok[T any](v T) Result[T]       { return Result[T]{Val: v} }
func Fail[T any](e error) Result[T] { return Result[T]{Err: e} }
func (r Result[T]) Get() (T, error) { return r.Val, r.Err }

func TResultType() {
	a := Ok(api.Remote())
	b := Fail[string](fmt.Errorf("x %s", api.Remote()))
	v, _ := a.Get()
	api.Log(nil, "a", v)
	w, err := b.Get()
	api.Log(nil, "b", w)
	api.Log(nil, "err", err)
}

type Base struct{ hooks []func(string) string }

func (b *Base) Use(f ...func(string) string) { b.hooks = append(b.hooks, f...) }
func (b Base) Run(s string) string {
	for _, h := range b.hooks {
		s = h(s)
	}
	return s
}

type Svc struct{ Base }

func TEmbeddedHooks() {
	s := &Svc{}
	s.Use(strings.TrimSpace, strings.TrimSpace)
	api.Log(nil, "r", s.Run(api.Remote()))
}

func THookReplaces() {
	s := &Svc{}
	s.Use(func(string) string { return "gone" })
	api.Log(nil, "r", s.Run(api.Remote()))
}
