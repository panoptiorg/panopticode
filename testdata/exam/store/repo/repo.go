// Package repo is a generic in-memory repository.
package repo

import (
	"errors"
	"slices"
)

var ErrNotFound = errors.New("not found")

type Entity[K comparable] interface {
	Key() K
}

type Repo[K comparable, T Entity[K]] struct {
	rows  map[K]T
	order []K
	hooks []func(T)
}

func New[K comparable, T Entity[K]]() *Repo[K, T] {
	return &Repo[K, T]{rows: map[K]T{}}
}

func (r *Repo[K, T]) OnSave(h func(T)) { r.hooks = append(r.hooks, h) }

func (r *Repo[K, T]) Save(e T) {
	k := e.Key()
	if _, ok := r.rows[k]; !ok {
		r.order = append(r.order, k)
	}
	r.rows[k] = e
	for _, h := range r.hooks {
		h(e)
	}
}

func (r *Repo[K, T]) Get(k K) (T, error) {
	e, ok := r.rows[k]
	if !ok {
		var zero T
		return zero, ErrNotFound
	}
	return e, nil
}

func (r *Repo[K, T]) Update(k K, fn func(*T)) error {
	e, err := r.Get(k)
	if err != nil {
		return err
	}
	fn(&e)
	r.Save(e)
	return nil
}

func (r *Repo[K, T]) Delete(k K) {
	delete(r.rows, k)
	r.order = slices.DeleteFunc(r.order, func(x K) bool { return x == k })
}

func (r *Repo[K, T]) Find(match func(T) bool) []T {
	var out []T
	for _, k := range r.order {
		if e := r.rows[k]; match == nil || match(e) {
			out = append(out, e)
		}
	}
	return out
}

// Index groups the keys of saved entities by a secondary attribute.
type Index[K comparable, T Entity[K]] struct {
	by   func(T) string
	keys map[string][]K
	repo *Repo[K, T]
}

func NewIndex[K comparable, T Entity[K]](r *Repo[K, T], by func(T) string) *Index[K, T] {
	ix := &Index[K, T]{by: by, keys: map[string][]K{}, repo: r}
	r.OnSave(func(e T) {
		a := ix.by(e)
		ix.keys[a] = append(ix.keys[a], e.Key())
	})
	return ix
}

func (ix *Index[K, T]) Lookup(attr string) []T {
	var out []T
	for _, k := range ix.keys[attr] {
		if e, err := ix.repo.Get(k); err == nil {
			out = append(out, e)
		}
	}
	return out
}
