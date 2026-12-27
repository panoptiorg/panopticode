package resilience

import (
	"context"
	"errors"
	"fmt"

	"example.com/exam/api"
	"example.com/exam/resilience/guard"
)

func TLimiterDeniesSecondCall() {
	ctx := context.Background()
	l := guard.NewLimiter(1)
	var denied []string
	l.OnDeny = func(k string) { denied = append(denied, k) }
	first := api.Remote()
	second := api.Remote()
	for _, key := range []string{"a", "a"} {
		if l.Allow(key) {
			api.Log(ctx, "served", first)
		} else {
			api.Log(ctx, "throttled", key, second)
		}
	}
	api.Log(ctx, "denied keys", denied)
}

func TBreakerRemembersLastError() {
	ctx := context.Background()
	b := &guard.Breaker{Threshold: 1}
	host := api.Remote()
	_, err := b.Do(func() (string, error) { return "", fmt.Errorf("dial %s", host) })
	api.Log(ctx, "first call", err)
	body := api.Remote()
	v, err := b.Do(func() (string, error) { return body, nil })
	api.Log(ctx, "second call", err)
	api.Log(ctx, "second value", v)
}

func TBreakerFallback() {
	ctx := context.Background()
	b := &guard.Breaker{Threshold: 3}
	cached := api.Remote()
	fresh := api.Remote()
	broken := api.Remote()
	ok := b.WithFallback(func() (string, error) { return fresh, nil }, "none")
	bad := b.WithFallback(func() (string, error) { return broken, errors.New("timeout") }, cached)
	api.Log(ctx, "ok path", ok)
	api.Log(ctx, "failed path", bad)
}

func TRetryHistory() {
	ctx := context.Background()
	payload := api.Remote()
	endpoint := api.Remote()
	history := guard.Retry(3, func(n int) error {
		if n < 2 {
			return fmt.Errorf("attempt %d to %s failed", n, endpoint)
		}
		api.Log(ctx, "delivering", "attempt", n)
		return nil
	})
	for _, a := range history {
		api.Log(ctx, "attempt", a.N, a.Err)
	}
	api.Log(ctx, "payload", payload)
}

type gateway interface {
	Charge(card string) (string, error)
}

type primary struct{}

func (primary) Charge(card string) (string, error) {
	return "", fmt.Errorf("primary unavailable")
}

type secondary struct{ receipts map[string]string }

func (s secondary) Charge(card string) (string, error) {
	s.receipts["last"] = card
	return "receipt-ok", nil
}

func TFailoverBetweenGateways() {
	ctx := context.Background()
	sec := secondary{receipts: map[string]string{}}
	card := api.Remote()
	cvv := api.Remote()
	var lastErr error
	for _, g := range []gateway{primary{}, sec} {
		id, err := g.Charge(card)
		if err != nil {
			lastErr = err
			continue
		}
		api.Log(ctx, "charged", id)
		break
	}
	api.Log(ctx, "stored", sec.receipts)
	api.Log(ctx, "earlier error", lastErr)
	api.Log(ctx, "cvv present", cvv != "")
}

type limited struct {
	next    func(context.Context, string) string
	limiter *guard.Limiter
}

func (l limited) Call(ctx context.Context, user string) string {
	if !l.limiter.Allow("global") {
		return "429"
	}
	return l.next(ctx, user)
}

func TDecoratorOverLimit() {
	ctx := context.Background()
	d := limited{
		next:    func(_ context.Context, u string) string { return "hello " + u },
		limiter: guard.NewLimiter(1),
	}
	a := d.Call(ctx, api.Remote())
	b := d.Call(ctx, api.Remote())
	api.Log(ctx, "first", a)
	api.Log(ctx, "second", b)
}

type bulkhead struct {
	slots chan struct{}
}

func (b bulkhead) run(f func()) (ran bool) {
	select {
	case b.slots <- struct{}{}:
		defer func() { <-b.slots }()
		f()
		return true
	default:
		return false
	}
}

func TNestedBulkhead() {
	ctx := context.Background()
	b := bulkhead{slots: make(chan struct{}, 1)}
	outer, inner := "idle", "idle"
	x := api.Remote()
	y := api.Remote()
	var innerRan bool
	b.run(func() {
		outer = x
		innerRan = b.run(func() { inner = y })
	})
	api.Log(ctx, "outer", outer)
	api.Log(ctx, "inner", inner, innerRan)
}

func safely(f func() string) (res string, err error) {
	defer func() {
		if r := recover(); r != nil {
			err = fmt.Errorf("recovered: %v", r)
			res = "unavailable"
		}
	}()
	return f(), nil
}

func TPanicToError() {
	ctx := context.Background()
	token := api.Remote()
	plain := api.Remote()
	r1, e1 := safely(func() string {
		var m map[string]int
		m[token] = 1
		return token
	})
	r2, e2 := safely(func() string { panic("bad session " + plain) })
	api.Log(ctx, "nil map", r1, e1)
	api.Log(ctx, "explicit", r2)
	api.Log(ctx, "explicit error", e2)
}
