// Package points counts loyalty points and tiers.
package points

import (
	"iter"
	"sync"
	"sync/atomic"
)

type Member struct {
	ID       string
	Nickname string
	Referrer string
	Points   int
}

type Tier struct {
	Name string
	From int
}

var (
	tiersOnce sync.Once
	tiers     []Tier
)

// Tiers gives the tiers from the highest to the lowest.
func Tiers() []Tier {
	tiersOnce.Do(func() {
		tiers = []Tier{{Name: "gold", From: 1000}, {Name: "silver", From: 100}, {Name: "base"}}
	})
	return tiers
}

func TierOf(points int) string {
	for _, t := range Tiers() {
		if points >= t.From {
			return t.Name
		}
	}
	return "none"
}

func Map[T, U any](in []T, f func(T) U) []U {
	out := make([]U, 0, len(in))
	for _, v := range in {
		out = append(out, f(v))
	}
	return out
}

func Filter[T any](seq iter.Seq[T], keep func(T) bool) iter.Seq[T] {
	return func(yield func(T) bool) {
		for v := range seq {
			if keep(v) && !yield(v) {
				return
			}
		}
	}
}

type Club struct {
	members []Member
	granted atomic.Int64
}

func (c *Club) Join(m ...Member) { c.members = append(c.members, m...) }

func (c *Club) All() iter.Seq[Member] {
	return func(yield func(Member) bool) {
		for _, m := range c.members {
			if !yield(m) {
				return
			}
		}
	}
}

// Grant adds points to every member at once.
func (c *Club) Grant(n int) {
	var wg sync.WaitGroup
	for i := range c.members {
		wg.Add(1)
		go func(m *Member) {
			defer wg.Done()
			m.Points += n
			c.granted.Add(int64(n))
		}(&c.members[i])
	}
	wg.Wait()
}

func (c *Club) Granted() int64 { return c.granted.Load() }

// Cache is a keyed cache that loads each key once.
type Cache[K comparable, V any] struct {
	mu   sync.Mutex
	data map[K]V
}

func (c *Cache[K, V]) Get(k K, load func(K) V) V {
	c.mu.Lock()
	defer c.mu.Unlock()
	if v, ok := c.data[k]; ok {
		return v
	}
	if c.data == nil {
		c.data = map[K]V{}
	}
	v := load(k)
	c.data[k] = v
	return v
}
