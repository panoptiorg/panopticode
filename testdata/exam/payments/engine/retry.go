package engine

import (
	"errors"
	"fmt"
)

type Acquirer interface {
	Authorize(pan string, amount int) (string, error)
}

var ErrBusy = errors.New("acquirer busy")

// Flaky answers busy a fixed number of times and then approves.
type Flaky struct {
	Failures int
	calls    int
}

func (f *Flaky) Authorize(pan string, amount int) (string, error) {
	f.calls++
	if f.calls <= f.Failures {
		return "", ErrBusy
	}
	return fmt.Sprintf("auth-%d-%d", amount, f.calls), nil
}

func AuthorizeWithRetry(a Acquirer, pan string, amount, attempts int, onRetry func(attempt int, err error)) (string, error) {
	var last error
	for i := 1; i <= attempts; i++ {
		code, err := a.Authorize(pan, amount)
		if err == nil {
			return code, nil
		}
		last = err
		onRetry(i, err)
	}
	return "", fmt.Errorf("authorize after %d attempts: %w", attempts, last)
}
