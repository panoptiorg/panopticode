// Package batch splits work into provider sized portions.
package batch

import "iter"

// Chunks yields consecutive portions of at most size items.
func Chunks[T any](items []T, size int) iter.Seq2[int, []T] {
	return func(yield func(int, []T) bool) {
		for n := 0; len(items) > 0; n++ {
			k := min(size, len(items))
			if !yield(n, items[:k]) {
				return
			}
			items = items[k:]
		}
	}
}

// Collector gathers items and flushes when the portion is full.
type Collector[T any] struct {
	Size  int
	Flush func([]T)
	buf   []T
}

func (c *Collector[T]) Add(v T) {
	c.buf = append(c.buf, v)
	if len(c.buf) >= c.Size {
		c.Close()
	}
}

func (c *Collector[T]) Close() {
	if len(c.buf) == 0 {
		return
	}
	c.Flush(c.buf)
	c.buf = nil
}
