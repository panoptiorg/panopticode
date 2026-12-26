// Package fan runs calls in parallel and keeps the order of the answers.
package fan

import "sync"

// Map calls fn for every item concurrently.
func Map[A, B any](items []A, fn func(A) B) []B {
	out := make([]B, len(items))
	var wg sync.WaitGroup
	for i, it := range items {
		wg.Add(1)
		go func() {
			defer wg.Done()
			out[i] = fn(it)
		}()
	}
	wg.Wait()
	return out
}

// Stage transforms a channel into another one.
func Stage[A, B any](in <-chan A, fn func(A) B) <-chan B {
	out := make(chan B)
	go func() {
		defer close(out)
		for v := range in {
			out <- fn(v)
		}
	}()
	return out
}

func Feed[A any](items ...A) <-chan A {
	ch := make(chan A, len(items))
	for _, it := range items {
		ch <- it
	}
	close(ch)
	return ch
}
