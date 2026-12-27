// Package store remembers the answers of operations already done.
package store

import "sync"

type Store[K comparable, V any] struct {
	mu   sync.RWMutex
	data map[K]V
}

func New[K comparable, V any]() *Store[K, V] { return &Store[K, V]{data: map[K]V{}} }

// Do returns the remembered value of k or runs fn and remembers its result.
func (s *Store[K, V]) Do(k K, fn func() V) (v V, replayed bool) {
	s.mu.Lock()
	defer s.mu.Unlock()
	if v, ok := s.data[k]; ok {
		return v, true
	}
	v = fn()
	s.data[k] = v
	return v, false
}

func (s *Store[K, V]) Get(k K) (V, bool) {
	s.mu.RLock()
	defer s.mu.RUnlock()
	v, ok := s.data[k]
	return v, ok
}

func (s *Store[K, V]) Put(k K, v V) {
	s.mu.Lock()
	defer s.mu.Unlock()
	s.data[k] = v
}
