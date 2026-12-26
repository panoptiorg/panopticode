// Package fn has small generic helpers.
package fn

import (
	"errors"
	"sort"
)

func Map[T, U any](in []T, f func(T) U) []U {
	out := make([]U, 0, len(in))
	for _, v := range in {
		out = append(out, f(v))
	}
	return out
}

func Filter[T any](in []T, keep func(T) bool) []T {
	var out []T
	for _, v := range in {
		if keep(v) {
			out = append(out, v)
		}
	}
	return out
}

func Reduce[T, A any](in []T, acc A, f func(A, T) A) A {
	for _, v := range in {
		acc = f(acc, v)
	}
	return acc
}

func Ptr[T any](v T) *T { return &v }

func Deref[T any](p *T, def T) T {
	if p == nil {
		return def
	}
	return *p
}

type Optional[T any] struct {
	v   T
	set bool
}

func Some[T any](v T) Optional[T] { return Optional[T]{v: v, set: true} }

func None[T any]() Optional[T] { return Optional[T]{} }

func (o Optional[T]) Get() (T, bool) { return o.v, o.set }

func (o Optional[T]) OrElse(def T) T {
	if o.set {
		return o.v
	}
	return def
}

type Result[T any] struct {
	Value T
	Err   error
}

func Try[T any](f func() (T, error)) Result[T] {
	v, err := f()
	return Result[T]{Value: v, Err: err}
}

func Then[T, U any](r Result[T], f func(T) (U, error)) Result[U] {
	if r.Err != nil {
		return Result[U]{Err: r.Err}
	}
	return Try(func() (U, error) { return f(r.Value) })
}

var ErrEmpty = errors.New("empty list")

func First[T any](in []T) (T, error) {
	var zero T
	if len(in) == 0 {
		return zero, ErrEmpty
	}
	return in[0], nil
}

func GroupBy[T any, K comparable](in []T, key func(T) K) map[K][]T {
	out := map[K][]T{}
	for _, v := range in {
		k := key(v)
		out[k] = append(out[k], v)
	}
	return out
}

func SortedKeys[V any](m map[string]V) []string {
	keys := make([]string, 0, len(m))
	for k := range m {
		keys = append(keys, k)
	}
	sort.Strings(keys)
	return keys
}

type Pair[A, B any] struct {
	Left  A
	Right B
}

func Zip[A, B any](a []A, b []B) []Pair[A, B] {
	var out []Pair[A, B]
	for i := 0; i < len(a) && i < len(b); i++ {
		out = append(out, Pair[A, B]{a[i], b[i]})
	}
	return out
}
