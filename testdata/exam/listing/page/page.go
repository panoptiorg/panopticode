// Package page has paging helpers and result types.
package page

type Page[T any] struct {
	Items []T
	Next  int
	Total int
}

func Paginate[T any](all []T, offset, size int) Page[T] {
	p := Page[T]{Total: len(all), Next: -1}
	if offset >= len(all) {
		return p
	}
	end := min(offset+size, len(all))
	p.Items = all[offset:end]
	if end < len(all) {
		p.Next = end
	}
	return p
}

// Walk calls fn for each page.
func Walk[T any](fetch func(offset int) Page[T], fn func(int, []T)) {
	for n, off := 0, 0; off >= 0; n++ {
		p := fetch(off)
		fn(n, p.Items)
		off = p.Next
	}
}

type Result[T any] struct {
	Value T
	Err   error
}

func Ok[T any](v T) Result[T] { return Result[T]{Value: v} }

func Fail[T any](err error) Result[T] { return Result[T]{Err: err} }

func Then[A, B any](r Result[A], fn func(A) (B, error)) Result[B] {
	if r.Err != nil {
		return Fail[B](r.Err)
	}
	v, err := fn(r.Value)
	if err != nil {
		return Fail[B](err)
	}
	return Ok(v)
}

func Partition[T any](rs []Result[T]) (ok []T, errs []error) {
	for _, r := range rs {
		if r.Err != nil {
			errs = append(errs, r.Err)
			continue
		}
		ok = append(ok, r.Value)
	}
	return ok, errs
}

type Option[T any] struct {
	v   T
	set bool
}

func Some[T any](v T) Option[T] { return Option[T]{v: v, set: true} }

func None[T any]() Option[T] { return Option[T]{} }

func (o Option[T]) OrElse(d T) T {
	if o.set {
		return o.v
	}
	return d
}

func Map[A, B any](in []A, fn func(A) B) []B {
	out := make([]B, 0, len(in))
	for _, v := range in {
		out = append(out, fn(v))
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
