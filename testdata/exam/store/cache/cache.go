// Package cache is a generic read-through cache.
package cache

type Cache[K comparable, V any] struct {
	items map[K]V
	Hits  int
}

func New[K comparable, V any]() *Cache[K, V] { return &Cache[K, V]{items: map[K]V{}} }

func (c *Cache[K, V]) GetOrLoad(k K, load func(K) (V, error)) (V, error) {
	if v, ok := c.items[k]; ok {
		c.Hits++
		return v, nil
	}
	v, err := load(k)
	if err == nil {
		c.items[k] = v
	}
	return v, err
}

func (c *Cache[K, V]) Get(k K) (V, bool) {
	v, ok := c.items[k]
	return v, ok
}

func (c *Cache[K, V]) Set(k K, v V) { c.items[k] = v }

func (c *Cache[K, V]) Invalidate(k K) { delete(c.items, k) }
