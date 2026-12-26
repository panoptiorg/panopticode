// Package guard has a rate limiter, a circuit breaker and a retry helper.
package guard

import (
	"errors"
	"fmt"
	"sync"
)

// Limiter is a fixed budget of calls per key.
type Limiter struct {
	mu     sync.Mutex
	budget int
	used   map[string]int
	OnDeny func(key string)
}

func NewLimiter(budget int) *Limiter {
	return &Limiter{budget: budget, used: map[string]int{}}
}

func (l *Limiter) Allow(key string) bool {
	l.mu.Lock()
	defer l.mu.Unlock()
	if l.used[key] >= l.budget {
		if l.OnDeny != nil {
			l.OnDeny(key)
		}
		return false
	}
	l.used[key]++
	return true
}

var ErrOpen = errors.New("circuit open")

type Breaker struct {
	Threshold int
	failures  int
	last      error
}

func (b *Breaker) Do(f func() (string, error)) (string, error) {
	if b.failures >= b.Threshold {
		return "", fmt.Errorf("%w after: %v", ErrOpen, b.last)
	}
	v, err := f()
	if err != nil {
		b.failures++
		b.last = err
		return "", err
	}
	b.failures = 0
	return v, nil
}

// WithFallback returns the fallback value when the breaker or f fail.
func (b *Breaker) WithFallback(f func() (string, error), fallback string) (out string) {
	out = fallback
	if v, err := b.Do(f); err == nil {
		out = v
	}
	return
}

type Attempt struct {
	N   int
	Err error
}

func Retry(times int, f func(n int) error) (history []Attempt) {
	for i := 1; i <= times; i++ {
		err := f(i)
		history = append(history, Attempt{N: i, Err: err})
		if err == nil {
			break
		}
	}
	return history
}
