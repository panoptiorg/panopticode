package facade

import (
	"context"
	"errors"
	"fmt"
	"log/slog"
	"strings"

	"example.com/exam/api"
	"example.com/exam/facade/clients"
	"example.com/exam/facade/page"
)

type ctxKey string

const (
	traceKey ctxKey = "trace"
	userKey  ctxKey = "user"
)

type handler func(ctx context.Context, req page.Request) page.Page

type middleware func(handler) handler

func withAccessLog(prefix string) middleware {
	return func(next handler) handler {
		return func(ctx context.Context, req page.Request) page.Page {
			trace, _ := ctx.Value(traceKey).(string)
			api.Log(ctx, "access", "prefix", prefix, "trace", trace, "sku", req.SKU)
			return next(ctx, req)
		}
	}
}

func chain(h handler, mw ...middleware) handler {
	for i := len(mw) - 1; i >= 0; i-- {
		h = mw[i](h)
	}
	return h
}

// TMiddlewareLog reads the trace id from the context but not the user.
func TMiddlewareLog() {
	ctx := context.WithValue(context.Background(), traceKey, api.Remote())
	ctx = context.WithValue(ctx, userKey, api.Remote())
	f := page.New(catalogWith("cup", ""), clients.FakeOffers{}, clients.FakeLogistics{})
	h := chain(f.Build, withAccessLog("v1"))
	p := h(ctx, page.Request{
		SKU:  api.Remote(),
		City: api.Remote(),
	})
	api.Log(ctx, "answer delivery", p.Delivery)
}

type apiError struct {
	Code    page.Code
	Public  string
	Private string
}

func (e apiError) Error() string { return fmt.Sprintf("%d %s", e.Code, e.Public) }

func toAPIError(err error) apiError {
	out := apiError{Code: page.Internal, Public: "try later", Private: err.Error()}
	if errors.Is(err, clients.ErrNotFound) {
		out.Code = page.NotFound
		out.Public = "no product"
	}
	return out
}

// TErrorMapping hides the downstream text from the public message.
func TErrorMapping() {
	src := clients.Broken{Err: clients.ErrNotFound, Addr: api.Remote()}
	_, err := src.Info(context.Background(), api.Remote())
	e := toAPIError(err)
	api.Log(context.Background(), "public", e.Error())
	api.Log(context.Background(), "private", e.Private)
}

// TJoinedErrors collects the failures of two calls.
func TJoinedErrors() {
	a := clients.Broken{Err: clients.ErrTimeout, Addr: api.Remote()}
	b := clients.Broken{Err: clients.ErrNotFound, Addr: api.Remote()}
	_, errA := a.List(context.Background(), "s")
	items, errB := b.List(context.Background(), api.Remote())
	joined := errors.Join(errA, errB)
	api.Log(context.Background(), "all", joined)
	api.Log(context.Background(), "first only", errA.Error())
	api.Log(context.Background(), "partial note", items[0].Note)
}

type view struct {
	lines []string
}

func (v *view) add(format string, args ...any) *view {
	v.lines = append(v.lines, fmt.Sprintf(format, args...))
	return v
}

// TStructuredLine renders the page to key=value pairs.
func TStructuredLine() {
	f := page.New(
		catalogWith(
			api.Remote(),
			api.Remote()),
		clients.FakeOffers{Items: []clients.Offer{{
			Seller: api.Remote(),
			Note:   api.Remote(),
			Price:  5,
		}}},
		clients.FakeLogistics{},
	)
	p := f.Build(context.Background(), page.Request{SKU: "s7", City: "Omsk"})
	v := &view{}
	v.add("title=%s", p.Title).add("seller=%s", p.Best.Seller)
	api.Log(context.Background(), strings.Join(v.lines, " "))
	api.Log(context.Background(), "attrs", slog.Group("page", slog.Int("price", p.Best.Price), slog.String("note", p.Best.Note)).String())
	api.Log(context.Background(), "code", p.Code, "delivery", p.Delivery)
}
