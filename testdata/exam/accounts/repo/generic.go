// Package repo is a small generic in-memory repository.
package repo

import (
	"errors"
	"fmt"
	"maps"
	"slices"
)

type Entity interface {
	Key() string
}

var ErrMissing = errors.New("record is missing")

type NotFound struct {
	Kind string
	ID   string
}

func (e *NotFound) Error() string { return fmt.Sprintf("%s %q not found", e.Kind, e.ID) }

func (e *NotFound) Unwrap() error { return ErrMissing }

type Repo[T Entity] struct {
	kind  string
	items map[string]T
}

func New[T Entity](kind string) *Repo[T] {
	return &Repo[T]{kind: kind, items: map[string]T{}}
}

func (r *Repo[T]) Put(v T) { r.items[v.Key()] = v }

func (r *Repo[T]) Get(id string) (T, error) {
	v, ok := r.items[id]
	if !ok {
		var zero T
		return zero, &NotFound{Kind: r.kind, ID: id}
	}
	return v, nil
}

// All returns the records sorted by key.
func (r *Repo[T]) All() []T {
	var out []T
	for _, k := range slices.Sorted(maps.Keys(r.items)) {
		out = append(out, r.items[k])
	}
	return out
}
