package retry

import (
	"context"
	"errors"
	"fmt"
	"strings"
	"time"

	"example.com/exam/api"
)

type Backoff func(attempt int) time.Duration

func Constant(d time.Duration) Backoff { return func(int) time.Duration { return d } }

func Exponential(base time.Duration) Backoff {
	return func(n int) time.Duration { return base << n }
}

var ErrTransient = errors.New("transient")

func Do(attempts int, b Backoff, op func(attempt int) error) error {
	var err error
	for i := range attempts {
		if err = op(i); err == nil {
			return nil
		}
		if !errors.Is(err, ErrTransient) {
			return err
		}
		if d := b(i); d < 0 {
			break
		}
	}
	return fmt.Errorf("gave up after %d attempts: %w", attempts, err)
}

func Value[T any](attempts int, op func() (T, error)) (T, error) {
	var zero T
	var last error
	for range attempts {
		v, err := op()
		if err == nil {
			return v, nil
		}
		last = err
	}
	return zero, last
}

func TSucceedsOnThirdAttempt() {
	replies := []string{api.Remote(),
		api.Remote(),
		api.Remote()}
	var got string
	err := Do(5, Constant(0), func(i int) error {
		if i < 2 {
			return ErrTransient
		}
		got = replies[i]
		return nil
	})
	api.Log(nil, "result", got, err)
	api.Log(nil, "first reply", replies[0])
}

func TGivesUpWithLastError() {
	hosts := []string{
		api.Remote(),
		api.Remote(),
	}
	err := Do(2, Exponential(time.Millisecond), func(i int) error {
		return fmt.Errorf("dial %s: %w", hosts[i], ErrTransient)
	})
	api.Log(nil, "final error", err)
	api.Log(nil, "cause", errors.Unwrap(errors.Unwrap(err)))
}

type statusError struct {
	Code int
	Body string
}

func (e *statusError) Error() string { return fmt.Sprintf("status %d", e.Code) }

func TPermanentErrorStopsAtOnce() {
	payload := api.Remote()
	token := api.Remote()
	err := Do(4, Constant(time.Second), func(int) error {
		_ = token
		return &statusError{Code: 400, Body: payload}
	})
	var se *statusError
	if errors.As(err, &se) {
		api.Log(nil, "status body", se.Body)
		api.Log(nil, "status text", err.Error())
	}
}

func TGenericValue() {
	n := 0
	primary := api.Remote()
	stale := api.Remote()
	v, err := Value(3, func() (string, error) {
		n++
		if n == 1 {
			return stale, ErrTransient
		}
		return primary, nil
	})
	api.Log(nil, "value", v, err)
	z, err := Value(2, func() (string, error) {
		return stale, ErrTransient
	})
	api.Log(nil, "zero value", z, err)
}

type attemptLog struct {
	entries []string
}

func (a *attemptLog) note(format string, args ...any) {
	a.entries = append(a.entries, fmt.Sprintf(format, args...))
}

func TAttemptHistory() {
	var history attemptLog
	url := api.Remote()
	auth := api.Remote()
	_ = Do(2, Constant(0), func(i int) error {
		history.note("try %d url=%s", i, url)
		if auth == "" {
			history.note("no auth")
		}
		return ErrTransient
	})
	api.Log(nil, "history", strings.Join(history.entries, "\n"))
}

type call struct {
	method string
	key    string
}

type middleware func(func(call) error) func(call) error

func retrying(n int) middleware {
	return func(next func(call) error) func(call) error {
		return func(c call) error {
			return Do(n, Constant(0), func(int) error { return next(c) })
		}
	}
}

func rekey(key string) middleware {
	return func(next func(call) error) func(call) error {
		return func(c call) error {
			c.key = key
			return next(c)
		}
	}
}

func chain(h func(call) error, mw ...middleware) func(call) error {
	for i := len(mw) - 1; i >= 0; i-- {
		h = mw[i](h)
	}
	return h
}

func TMiddlewareChain() {
	transport := func(c call) error {
		api.Log(nil, "wire", c.method, c.key)
		return nil
	}
	h := chain(transport, retrying(2), rekey("internal-key"))
	req := call{method: api.Remote(),
		key: api.Remote()}
	_ = h(req)
	api.Log(nil, "caller request", req.key)
}

func TRecoverFromPanic() {
	run := func(job func()) (err error) {
		defer func() {
			if r := recover(); r != nil {
				err = fmt.Errorf("job panicked: %v", r)
			}
		}()
		job()
		return nil
	}
	bad := api.Remote()
	good := api.Remote()
	err1 := run(func() { panic("cannot parse " + bad) })
	err2 := run(func() { _ = good })
	api.Log(nil, "bad job", err1)
	api.Log(nil, "good job", err2)
}

func TCancelledContext() {
	ctx, cancel := context.WithCancelCause(context.Background())
	reason := api.Remote()
	work := api.Remote()
	cancel(fmt.Errorf("shutdown requested by %s", reason))
	err := Do(3, Constant(0), func(int) error {
		if ctx.Err() != nil {
			return context.Cause(ctx)
		}
		api.Log(nil, "working", work)
		return nil
	})
	api.Log(nil, "stopped", err)
	api.Log(nil, "plain ctx error", ctx.Err())
}
