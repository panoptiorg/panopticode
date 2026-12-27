package gen

import (
	"cmp"
	"maps"
	"slices"
	"sort"
	"strings"

	"example.com/exam/api"
)

func ident[T any](v T) T { return v }

func T_genericIdent() {
	a := ident(api.Remote())
	b := ident("clean")
	api.Log(nil, "a", a)
	api.Log(nil, "b", b)
}

func mapf[T, U any](in []T, f func(T) U) []U {
	out := make([]U, 0, len(in))
	for _, v := range in {
		out = append(out, f(v))
	}
	return out
}

type rec struct{ id, secret string }

func T_genericMap() {
	rs := []rec{{id: "1", secret: api.Remote()}}
	ids := mapf(rs, func(r rec) string { return r.id })
	secs := mapf(rs, func(r rec) string { return r.secret })
	api.Log(nil, "ids", ids)
	api.Log(nil, "secs", secs)
}

func filter[T any](in []T, keep func(T) bool) []T {
	var out []T
	for _, v := range in {
		if keep(v) {
			out = append(out, v)
		}
	}
	return out
}

func T_genericFilter() {
	out := filter([]string{api.Remote()}, func(s string) bool { return s != "" })
	api.Log(nil, "out", out)
}

type Stack[T any] struct{ items []T }

func (s *Stack[T]) Push(v T) { s.items = append(s.items, v) }
func (s *Stack[T]) Pop() (T, bool) {
	var zero T
	if len(s.items) == 0 {
		return zero, false
	}
	v := s.items[len(s.items)-1]
	s.items = s.items[:len(s.items)-1]
	return v, true
}

func T_genericStack() {
	a, b := &Stack[string]{}, &Stack[string]{}
	a.Push(api.Remote())
	b.Push("clean")
	x, _ := a.Pop()
	y, _ := b.Pop()
	api.Log(nil, "x", x)
	api.Log(nil, "y", y)
}

type Cache[K comparable, V any] struct{ m map[K]V }

func NewCache[K comparable, V any]() *Cache[K, V] { return &Cache[K, V]{m: map[K]V{}} }
func (c *Cache[K, V]) Set(k K, v V)               { c.m[k] = v }
func (c *Cache[K, V]) Get(k K) V                  { return c.m[k] }

func T_genericCache() {
	a := NewCache[string, string]()
	b := NewCache[string, string]()
	a.Set("k", api.Remote())
	b.Set("k", "clean")
	api.Log(nil, "a", a.Get("k"))
	api.Log(nil, "b", b.Get("k"))
}

type Number interface{ ~int | ~float64 }

type Named interface{ Name() string }
type acct struct{ n, pin string }

func (a acct) Name() string { return a.n }

func names[T Named](xs ...T) string {
	var parts []string
	for _, x := range xs {
		parts = append(parts, x.Name())
	}
	return strings.Join(parts, ",")
}

func T_genericConstraint() {
	api.Log(nil, "names", names(acct{n: api.Remote(), pin: "0"}))
	api.Log(nil, "pins", names(acct{n: "bob", pin: api.Remote()}))
}

type Result[T any] struct {
	Val T
	Err string
}

func ok[T any](v T) Result[T]        { return Result[T]{Val: v} }
func fail[T any](e string) Result[T] { return Result[T]{Err: e} }

func T_genericResult() {
	a := ok(api.Remote())
	b := fail[string](api.Remote())
	api.Log(nil, "aval", a.Val)
	api.Log(nil, "aerr", a.Err)
	api.Log(nil, "bval", b.Val)
	api.Log(nil, "berr", b.Err)
}

func first[T any](xs []T) (T, bool) {
	for _, x := range xs {
		return x, true
	}
	var z T
	return z, false
}

func T_genericFirst() {
	v, _ := first([]string{"a", api.Remote()})
	api.Log(nil, "v", v)
}

func Ptr[T any](v T) *T { return &v }

func T_genericPtr() {
	p := Ptr(api.Remote())
	q := Ptr("clean")
	api.Log(nil, "p", *p)
	api.Log(nil, "q", *q)
}

func T_slicesClone() {
	a := []string{api.Remote()}
	b := slices.Clone(a)
	a[0] = "clean"
	api.Log(nil, "a", a)
	api.Log(nil, "b", b)
}

func T_slicesContains() {
	a := []string{api.Remote(), "x"}
	found := slices.Contains(a, "x")
	i := slices.Index(a, "x")
	api.Log(nil, "found", found, i)
	api.Log(nil, "elem", a[i])
}

func T_mapsKeys() {
	m := map[string]string{api.Remote(): "v", "k2": "w"}
	keys := slices.Sorted(maps.Keys(m))
	vals := slices.Collect(maps.Values(m))
	api.Log(nil, "keys", keys)
	api.Log(nil, "vals", vals)
}

func T_sortSlice() {
	rs := []rec{{id: "b", secret: "s"}, {id: "a", secret: api.Remote()}}
	sort.Slice(rs, func(i, j int) bool { return rs[i].id < rs[j].id })
	api.Log(nil, "ids", rs[0].id, rs[1].id)
	api.Log(nil, "secret", rs[0].secret)
}

func T_slicesSortFunc() {
	rs := []rec{{id: api.Remote()}, {id: "a"}}
	slices.SortFunc(rs, func(x, y rec) int {
		return cmp.Compare(x.id, y.id)
	})
	api.Log(nil, "rs", rs)
}

type byID []rec

func (b byID) Len() int           { return len(b) }
func (b byID) Less(i, j int) bool { return b[i].id < b[j].id }
func (b byID) Swap(i, j int)      { b[i], b[j] = b[j], b[i] }

func T_sortInterface() {
	rs := byID{{id: "z", secret: api.Remote()}, {id: "a"}}
	sort.Sort(rs)
	api.Log(nil, "first", rs[0].secret)
}

func T_slicesIndexFunc() {
	rs := []rec{{id: "a", secret: api.Remote()}}
	i := slices.IndexFunc(rs, func(r rec) bool { return r.id == "a" })
	api.Log(nil, "id", rs[i].id)
	api.Log(nil, "sec", rs[i].secret)
}

func T_genericZero() {
	v := zeroOf(api.Remote())
	api.Log(nil, "v", v)
}

func zeroOf[T any](T) T {
	var z T
	return z
}

type List[T any] struct {
	head *elem[T]
}
type elem[T any] struct {
	v    T
	next *elem[T]
}

func (l *List[T]) Push(v T) { l.head = &elem[T]{v: v, next: l.head} }
func (l *List[T]) All() []T {
	var out []T
	for e := l.head; e != nil; e = e.next {
		out = append(out, e.v)
	}
	return out
}

func T_genericList() {
	l := &List[string]{}
	l.Push(api.Remote())
	l.Push("b")
	api.Log(nil, "all", l.All())
}
