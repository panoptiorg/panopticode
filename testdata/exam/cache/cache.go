package cache

import "sync"

type LRU struct {
	mu    sync.Mutex
	cap   int
	order []string
	data  map[string]string
}

func NewLRU(capacity int) *LRU {
	return &LRU{cap: capacity, data: map[string]string{}}
}

func (l *LRU) Put(k, v string) {
	l.mu.Lock()
	defer l.mu.Unlock()
	if _, ok := l.data[k]; !ok {
		l.order = append(l.order, k)
		if len(l.order) > l.cap {
			oldest := l.order[0]
			l.order = l.order[1:]
			delete(l.data, oldest)
		}
	}
	l.data[k] = v
}

func (l *LRU) Get(k string) (string, bool) {
	l.mu.Lock()
	defer l.mu.Unlock()
	v, ok := l.data[k]
	return v, ok
}

type Loader[K comparable, V any] struct {
	mu    sync.Mutex
	items map[K]V
	load  func(K) V
}

func NewLoader[K comparable, V any](load func(K) V) *Loader[K, V] {
	return &Loader[K, V]{items: map[K]V{}, load: load}
}

func (l *Loader[K, V]) Get(k K) V {
	l.mu.Lock()
	defer l.mu.Unlock()
	if v, ok := l.items[k]; ok {
		return v
	}
	v := l.load(k)
	l.items[k] = v
	return v
}

func (l *Loader[K, V]) Invalidate(k K) {
	l.mu.Lock()
	defer l.mu.Unlock()
	delete(l.items, k)
}
