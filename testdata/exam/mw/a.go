package mw

import (
	"context"
	"errors"
	"fmt"
	"strings"

	"example.com/exam/api"
)

type Request struct {
	User, Path, Body, Auth string
	Headers                map[string]string
}
type Response struct {
	Code int
	Body string
}

type Handler func(context.Context, *Request) (*Response, error)
type Middleware func(Handler) Handler

func Chain(h Handler, m ...Middleware) Handler {
	for i := len(m) - 1; i >= 0; i-- {
		h = m[i](h)
	}
	return h
}

func Logging(next Handler) Handler {
	return func(ctx context.Context, r *Request) (*Response, error) {
		api.Log(nil, "request", r.Path)
		res, err := next(ctx, r)
		if err != nil {
			api.Log(nil, "failed", err)
			return nil, err
		}
		api.Log(nil, "response", res.Body)
		return res, nil
	}
}

func Redact(next Handler) Handler {
	return func(ctx context.Context, r *Request) (*Response, error) {
		r.Auth = "***"
		return next(ctx, r)
	}
}

func echo(_ context.Context, r *Request) (*Response, error) {
	return &Response{Code: 200, Body: r.Body}, nil
}

func TChain() {
	h := Chain(echo, Logging)
	h(context.Background(), &Request{Path: api.Remote(), Body: api.Remote(), Auth: api.Remote()})
}

func TChainRedact() {
	h := Chain(func(_ context.Context, r *Request) (*Response, error) {
		api.Log(nil, "auth", r.Auth)
		api.Log(nil, "user", r.User)
		return &Response{}, nil
	}, Redact)
	h(context.Background(), &Request{User: api.Remote(), Auth: api.Remote()})
}

func TChainError() {
	h := Chain(func(_ context.Context, r *Request) (*Response, error) {
		return nil, fmt.Errorf("bad user %q", r.User)
	}, Logging)
	h(context.Background(), &Request{User: api.Remote(), Body: api.Remote()})
}

type ctxKey int

const (
	keyUser ctxKey = iota
	keyRequestID
	keyTenant
)

func WithUser(ctx context.Context, u string) context.Context {
	return context.WithValue(ctx, keyUser, u)
}
func WithRequestID(ctx context.Context, id string) context.Context {
	return context.WithValue(ctx, keyRequestID, id)
}
func UserFrom(ctx context.Context) string {
	u, _ := ctx.Value(keyUser).(string)
	return u
}
func RequestID(ctx context.Context) string {
	u, _ := ctx.Value(keyRequestID).(string)
	return u
}

func TContextValues() {
	ctx := WithUser(context.Background(), api.Remote())
	ctx = WithRequestID(ctx, api.Remote())
	api.Log(nil, "user", UserFrom(ctx))
	api.Log(nil, "rid", RequestID(ctx))
}

func TContextOneKey() {
	ctx := WithUser(context.Background(), api.Remote())
	api.Log(nil, "rid", RequestID(ctx))
	api.Log(nil, "tenant", ctx.Value(keyTenant))
}

type keyA struct{}
type keyB struct{}

func TContextStructKeys() {
	ctx := context.WithValue(context.Background(), keyA{}, api.Remote())
	ctx = context.WithValue(ctx, keyB{}, api.Remote())
	a, _ := ctx.Value(keyA{}).(string)
	api.Log(nil, "a", a)
}

type info struct{ User, Trace string }
type infoKey struct{}

func TContextStruct() {
	ctx := context.WithValue(context.Background(), infoKey{}, &info{User: api.Remote(), Trace: api.Remote()})
	func(ctx context.Context) {
		in, ok := ctx.Value(infoKey{}).(*info)
		if ok {
			api.Log(nil, "trace", in.Trace)
		}
	}(ctx)
}

func Auth(next Handler) Handler {
	return func(ctx context.Context, r *Request) (*Response, error) {
		return next(WithUser(ctx, r.Headers["user"]), r)
	}
}

func TAuthMiddleware() {
	h := Auth(func(ctx context.Context, r *Request) (*Response, error) {
		api.Log(nil, "u", UserFrom(ctx))
		return &Response{}, nil
	})
	h(context.Background(), &Request{Headers: map[string]string{"user": api.Remote(), "x": api.Remote()}})
}

type UnaryHandler func(ctx context.Context, req any) (any, error)
type Interceptor func(ctx context.Context, req any, method string, next UnaryHandler) (any, error)

func chainI(is []Interceptor, method string, h UnaryHandler) UnaryHandler {
	if len(is) == 0 {
		return h
	}
	return func(ctx context.Context, req any) (any, error) {
		return is[0](ctx, req, method, chainI(is[1:], method, h))
	}
}

type ping struct{ Msg, Secret string }
type pong struct{ Msg string }

func TInterceptorRecursive() {
	logI := func(ctx context.Context, req any, method string, next UnaryHandler) (any, error) {
		api.Log(nil, "call", method, req)
		return next(ctx, req)
	}
	h := chainI([]Interceptor{logI}, "Ping", func(_ context.Context, req any) (any, error) {
		p := req.(*ping)
		return &pong{Msg: p.Msg}, nil
	})
	res, _ := h(context.Background(), &ping{Msg: api.Remote(), Secret: api.Remote()})
	api.Log(nil, "res", res)
}

func Recover(next func()) (err error) {
	defer func() {
		if p := recover(); p != nil {
			err = fmt.Errorf("panic: %v", p)
		}
	}()
	next()
	return nil
}

func TRecover() {
	v := api.Remote()
	err := Recover(func() { panic("bad " + v) })
	api.Log(nil, "err", err)
	err2 := Recover(func() {})
	api.Log(nil, "ok", err2)
}

type Router struct {
	routes map[string]Handler
	mws    []Middleware
}

func NewRouter() *Router                      { return &Router{routes: map[string]Handler{}} }
func (rt *Router) Use(m Middleware)           { rt.mws = append(rt.mws, m) }
func (rt *Router) Handle(p string, h Handler) { rt.routes[p] = Chain(h, rt.mws...) }
func (rt *Router) Serve(r *Request) (*Response, error) {
	h, ok := rt.routes[r.Path]
	if !ok {
		return nil, errors.New("no route " + r.Path)
	}
	return h(context.Background(), r)
}

func TRouter() {
	rt := NewRouter()
	rt.Use(Logging)
	rt.Handle("/e", echo)
	rt.Serve(&Request{Path: "/e", Body: api.Remote(), Auth: api.Remote()})
}

func TRouterMissing() {
	rt := NewRouter()
	_, err := rt.Serve(&Request{Path: api.Remote(), Body: api.Remote()})
	api.Log(nil, "err", err)
}

func TRouterTwo() {
	rt := NewRouter()
	rt.Handle("a", func(_ context.Context, r *Request) (*Response, error) {
		api.Log(nil, "a", r.User)
		return nil, nil
	})
	rt.Handle("b", func(_ context.Context, r *Request) (*Response, error) {
		api.Log(nil, "b", r.Body)
		return nil, nil
	})
	rt.Serve(&Request{Path: "a", User: api.Remote(), Body: api.Remote()})
}

type Logger struct{ fields []any }

func (l *Logger) With(k string, v any) *Logger {
	f := append(append([]any{}, l.fields...), k, v)
	return &Logger{fields: f}
}
func (l *Logger) Info(msg string) { api.Log(nil, msg, l.fields...) }

func TLoggerWith() {
	root := &Logger{}
	a := root.With("user", api.Remote())
	b := root.With("id", api.Remote())
	a.Info("a")
	b.Info("b")
	root.Info("root")
}

func TLoggerNested() {
	l := (&Logger{}).With("svc", "x")
	req := l.With("rid", api.Remote())
	l.Info("base")
	req.Info("req")
}

type MapLogger struct{ f map[string]any }

func (l MapLogger) With(k string, v any) MapLogger {
	m := make(map[string]any, len(l.f)+1)
	for k, v := range l.f {
		m[k] = v
	}
	m[k] = v
	return MapLogger{f: m}
}

func TMapLogger() {
	base := MapLogger{}.With("app", "a")
	child := base.With("token", api.Remote())
	api.Log(nil, "base", base.f)
	api.Log(nil, "child", child.f["token"])
	api.Log(nil, "app", child.f["app"])
}

type loggerKey struct{}

func TLoggerInContext() {
	l := (&Logger{}).With("u", api.Remote())
	ctx := context.WithValue(context.Background(), loggerKey{}, l)
	ctx.Value(loggerKey{}).(*Logger).Info("from ctx")
}

type prefixLogger struct{ prefix string }

func (p prefixLogger) Printf(format string, a ...any) {
	api.Log(nil, "p", p.prefix+strings.TrimSpace(fmt.Sprintf(format, a...)))
}

func TPrefixLogger() {
	p := prefixLogger{prefix: api.Remote()}
	q := prefixLogger{prefix: "q:"}
	p.Printf("start %d", 1)
	q.Printf("value %s", api.Remote())
	q.Printf("len %d", len(api.Remote()))
}
