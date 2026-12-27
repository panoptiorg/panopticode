package er

import (
	"context"
	"errors"
	"fmt"
	"strconv"
	"strings"
	"sync"

	"example.com/exam/api"
)

type Code int

const (
	NotFound Code = iota + 1
	Invalid
	Internal
)

type Error struct {
	Code    Code
	Message string
	Detail  string
	cause   error
}

func (e *Error) Error() string { return fmt.Sprintf("%d: %s", e.Code, e.Message) }
func (e *Error) Unwrap() error { return e.cause }

func E(c Code, msg string, cause error) error {
	return &Error{Code: c, Message: msg, cause: cause}
}

func TErrorType() {
	err := &Error{
		Message: api.Remote(),
		Detail:  api.Remote(),
	}
	api.Log(nil, "err", error(err))
}

func TErrorWrapCause() {
	cause := errors.New(api.Remote())
	err := E(Internal, "db", cause)
	api.Log(nil, "err", err)
	api.Log(nil, "cause", errors.Unwrap(err))
}

func TErrorsAs() {
	err := fmt.Errorf("ctx: %w", &Error{
		Message: api.Remote(),
		Detail:  api.Remote(),
	})
	var e *Error
	if errors.As(err, &e) {
		api.Log(nil, "detail", e.Detail)
	}
}

type Resp struct {
	Status int
	Text   string
}

var ErrMissing = errors.New("missing")

func toResp(err error) Resp {
	var e *Error
	switch {
	case errors.Is(err, ErrMissing):
		return Resp{404, "not found"}
	case errors.As(err, &e):
		return Resp{int(e.Code), e.Message}
	default:
		return Resp{500, err.Error()}
	}
}

func TMapSentinel() {
	r := toResp(fmt.Errorf("user %s: %w", api.Remote(), ErrMissing))
	api.Log(nil, "r", r)
}

func TMapTyped() {
	r := toResp(E(Invalid, api.Remote(), errors.New(api.Remote())))
	api.Log(nil, "r", r.Text)
}

func TMapDefault() {
	r := toResp(errors.New(api.Remote()))
	api.Log(nil, "r", r.Text)
}

func retry(n int, f func() error) error {
	var err error
	for i := 0; i < n; i++ {
		if err = f(); err == nil {
			return nil
		}
	}
	return fmt.Errorf("after %d tries: %w", n, err)
}

func TRetryResult() {
	var got string
	tries := 0
	err := retry(3, func() error {
		tries++
		if tries < 2 {
			return errors.New("busy")
		}
		got = api.Remote()
		return nil
	})
	api.Log(nil, "got", got)
	api.Log(nil, "err", err)
}

func TRetryFail() {
	id := api.Remote()
	err := retry(2, func() error { return errors.New("no " + id) })
	api.Log(nil, "err", err)
}

func retryT[T any](n int, f func() (T, error)) (res T, err error) {
	for range n {
		res, err = f()
		if err == nil {
			break
		}
	}
	return
}

func TRetryGeneric() {
	v, err := retryT(3, func() (Resp, error) {
		return Resp{200, api.Remote()}, nil
	})
	api.Log(nil, "v", v, err)
}

type Breaker struct {
	fails, max int
	last       error
}

var ErrOpen = errors.New("open")

func (b *Breaker) Do(f func() (string, error)) (string, error) {
	if b.fails >= b.max {
		return "", ErrOpen
	}
	v, err := f()
	if err != nil {
		b.fails++
		b.last = err
		return "", err
	}
	b.fails = 0
	return v, nil
}

func TBreaker() {
	b := &Breaker{max: 1}
	v, err := b.Do(func() (string, error) { return api.Remote(), nil })
	api.Log(nil, "v", v, err)
	_, err = b.Do(func() (string, error) { return "", errors.New(api.Remote()) })
	api.Log(nil, "last", b.last)
	_, err = b.Do(func() (string, error) { return api.Remote(), nil })
	api.Log(nil, "open", err)
}

type Tx struct {
	writes    []string
	committed bool
}
type DB struct {
	rows []string
	undo []string
}

func (db *DB) WithTx(ctx context.Context, f func(context.Context, *Tx) error) error {
	tx := &Tx{}
	if err := f(ctx, tx); err != nil {
		db.undo = append(db.undo, tx.writes...)
		return fmt.Errorf("tx: %w", err)
	}
	db.rows = append(db.rows, tx.writes...)
	return nil
}

func TTxCommit() {
	db := &DB{}
	db.WithTx(context.Background(), func(_ context.Context, tx *Tx) error {
		tx.writes = append(tx.writes, api.Remote())
		return nil
	})
	api.Log(nil, "rows", db.rows)
	api.Log(nil, "undo", db.undo)
}

func TTxRollback() {
	db := &DB{}
	err := db.WithTx(context.Background(), func(_ context.Context, tx *Tx) error {
		tx.writes = append(tx.writes, api.Remote())
		return errors.New("conflict")
	})
	api.Log(nil, "rows", db.rows)
	api.Log(nil, "undo", db.undo)
	api.Log(nil, "err", err)
}

type txKey struct{}

func inTx(ctx context.Context, f func(context.Context) error) error {
	t := &Tx{}
	err := f(context.WithValue(ctx, txKey{}, t))
	t.committed = err == nil
	api.Log(nil, "writes", t.writes)
	return err
}
func write(ctx context.Context, v string) {
	if t, ok := ctx.Value(txKey{}).(*Tx); ok {
		t.writes = append(t.writes, v)
	}
}

func TTxContext() {
	inTx(context.Background(), func(ctx context.Context) error {
		write(ctx, api.Remote())
		return nil
	})
}

type Cache struct {
	mu   sync.RWMutex
	m    map[string]string
	load func(string) (string, error)
}

func (c *Cache) Get(k string) (string, error) {
	c.mu.RLock()
	v, ok := c.m[k]
	c.mu.RUnlock()
	if ok {
		return v, nil
	}
	v, err := c.load(k)
	if err != nil {
		return "", err
	}
	c.mu.Lock()
	defer c.mu.Unlock()
	c.m[k] = v
	return v, nil
}

func TCacheAside() {
	c := &Cache{m: map[string]string{}, load: func(k string) (string, error) { return k + "=" + api.Remote(), nil }}
	a, _ := c.Get("x")
	b, _ := c.Get("x")
	api.Log(nil, "a", a)
	api.Log(nil, "b", b)
}

func TCacheKeys() {
	c := map[string]string{}
	c["token"] = api.Remote()
	c["name"] = api.Remote()
	api.Log(nil, "name", c["name"])
}

func TCacheDelete() {
	c := map[string]string{"k": api.Remote()}
	delete(c, "k")
	api.Log(nil, "v", c["k"])
}

type call struct {
	wg  sync.WaitGroup
	val string
	err error
}
type Group struct {
	mu sync.Mutex
	m  map[string]*call
}

func (g *Group) Do(key string, fn func() (string, error)) (string, error) {
	g.mu.Lock()
	if g.m == nil {
		g.m = map[string]*call{}
	}
	if c, ok := g.m[key]; ok {
		g.mu.Unlock()
		c.wg.Wait()
		return c.val, c.err
	}
	c := &call{}
	c.wg.Add(1)
	g.m[key] = c
	g.mu.Unlock()
	c.val, c.err = fn()
	c.wg.Done()
	g.mu.Lock()
	delete(g.m, key)
	g.mu.Unlock()
	return c.val, c.err
}

func TSingleFlight() {
	var g Group
	v, err := g.Do("k", func() (string, error) { return api.Remote(), nil })
	api.Log(nil, "v", v, err)
	w, _ := g.Do("k", func() (string, error) { return "static", nil })
	api.Log(nil, "w", w)
}

func parsePort(s string) (int, error) {
	n, err := strconv.Atoi(s)
	if err != nil {
		return 0, fmt.Errorf("port: %w", err)
	}
	return n, nil
}

func TParseError() {
	_, err := parsePort(api.Remote())
	api.Log(nil, "err", err)
}

type multi struct{ errs []error }

func (m *multi) add(err error) {
	if err != nil {
		m.errs = append(m.errs, err)
	}
}

func TErrorList() {
	var m multi
	m.add(nil)
	m.add(errors.New(api.Remote()))
	m.add(fmt.Errorf("x %v", api.Remote()))
	api.Log(nil, "joined", errors.Join(m.errs...))
}

func TDeferWrap() {
	do := func(id string) (err error) {
		defer func() {
			if err != nil {
				err = fmt.Errorf("op %s: %w", id, err)
			}
		}()
		return errors.New("boom")
	}
	api.Log(nil, "e", do(api.Remote()))
}

type FieldError struct{ Field, Value string }

func (f FieldError) Error() string { return "invalid " + f.Field }

func require(field, v string) error {
	if strings.TrimSpace(v) == "" {
		return FieldError{field, v}
	}
	return nil
}

func firstError(errs ...error) error {
	for _, e := range errs {
		if e != nil {
			return e
		}
	}
	return nil
}

func TValidate() {
	name := api.Remote()
	err := firstError(require("name", name), require(name, ""))
	api.Log(nil, "err", err)
}

func TValidateFirst() {
	name := api.Remote()
	err := firstError(require("id", ""), require(name, ""))
	api.Log(nil, "err", err)
}

func TRedactedError() {
	err := error(FieldError{Field: "pw", Value: api.Remote()})
	api.Log(nil, "err", err)
	var f FieldError
	if errors.As(err, &f) {
		api.Log(nil, "field", f.Field)
		api.Log(nil, "value", f.Value)
	}
}
