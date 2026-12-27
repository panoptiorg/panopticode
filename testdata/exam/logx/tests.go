package logx

import (
	"context"
	"errors"
	"fmt"
	"strings"

	"example.com/exam/api"
	"example.com/exam/logx/logger"
)

func TChildLoggerFields() {
	ctx := context.Background()
	root := logger.New(logger.Info)
	child := root.With(logger.String("user", api.Remote()))
	child.Info(ctx, "child line")
	root.Debug(ctx, "root trace", logger.String("query", api.Remote()))
	root.Info(ctx, "root line", logger.String("op", "list"))
}

func TDebugBelowLevel() {
	ctx := context.Background()
	l := logger.New(logger.Info)
	body := api.Remote()
	id := api.Remote()
	var captured []string
	l.AddHook(func(msg string, f []logger.Field) { captured = append(captured, fmt.Sprint(f)) })
	l.Debug(ctx, "request body", logger.String("body", body))
	l.Info(ctx, "request", logger.String("id", id))
	api.Log(ctx, "captured", captured)
}

func TMaskedField() {
	ctx := context.Background()
	l := logger.New(logger.Debug)
	l.Info(ctx, "login",
		logger.String("login", api.Remote()),
		logger.Masked("password", api.Remote()),
	)
}

func TLoggerFromContext() {
	l := logger.New(logger.Debug).With(logger.String("session", api.Remote()))
	ctx := logger.Into(context.Background(), l)
	handle(ctx, api.Remote())
	handle(context.Background(), api.Remote())
}

func handle(ctx context.Context, item string) {
	logger.Of(ctx).Info(ctx, "handling", logger.String("item", item))
}

func TErrorField() {
	ctx := context.Background()
	l := logger.New(logger.Error)
	path := api.Remote()
	note := api.Remote()
	err := fmt.Errorf("open %s: %w", path, errors.ErrUnsupported)
	l.Error(ctx, "failed", logger.Err(err))
	l.Info(ctx, "note", logger.String("note", note))
}

type ctxFields struct{}

func annotate(ctx context.Context, k, v string) context.Context {
	prev, _ := ctx.Value(ctxFields{}).(map[string]string)
	next := map[string]string{k: v}
	for pk, pv := range prev {
		next[pk] = pv
	}
	return context.WithValue(ctx, ctxFields{}, next)
}

func TContextFieldMaps() {
	base := annotate(context.Background(), "trace", api.Remote())
	withUser := annotate(base, "user", api.Remote())
	withCard := annotate(base, "card", api.Remote())
	api.Log(base, "base", base.Value(ctxFields{}))
	api.Log(withUser, "user", withUser.Value(ctxFields{}))
	fields, _ := withCard.Value(ctxFields{}).(map[string]string)
	api.Log(withCard, "card trace only", fields["trace"])
}

type span struct {
	name  string
	attrs []string
}

func (s *span) set(a string) { s.attrs = append(s.attrs, a) }

func (s *span) end(ctx context.Context) {
	api.Log(ctx, "span "+s.name, strings.Join(s.attrs, ","))
}

func TDeferredSpans() {
	ctx := context.Background()
	outer := &span{name: "outer"}
	inner := &span{name: "inner"}
	shadow := &span{name: "shadow"}
	shadow.set(api.Remote())
	defer outer.end(ctx)
	func() {
		defer inner.end(ctx)
		inner.set(api.Remote())
	}()
	outer.set(api.Remote())
}

func process(ctx context.Context, order, customer string) (status string) {
	status = "started"
	defer func() {
		if r := recover(); r != nil {
			status = fmt.Sprint("crashed: ", r)
		}
		api.Log(ctx, "process finished", status)
	}()
	if customer == "" {
		return "anonymous order " + order
	}
	panic("unknown customer " + customer)
}

func TRecoverSetsNamedResult() {
	ctx := context.Background()
	a := process(ctx, api.Remote(), "")
	b := process(ctx,
		api.Remote(),
		api.Remote(),
	)
	api.Log(ctx, "first", a)
	api.Log(ctx, "second", b)
}

type sink interface {
	write(ctx context.Context, line string)
}

type apiSink struct{ prefix string }

func (s apiSink) write(ctx context.Context, line string) { api.Log(ctx, s.prefix, line) }

type bufferSink struct{ lines *[]string }

func (b bufferSink) write(_ context.Context, line string) { *b.lines = append(*b.lines, line) }

func tee(sinks ...sink) func(context.Context, string) {
	return func(ctx context.Context, line string) {
		for _, s := range sinks {
			s.write(ctx, line)
		}
	}
}

func TTeeAndBuffer() {
	ctx := context.Background()
	var audit, debug []string
	toAudit := tee(apiSink{prefix: "audit"}, bufferSink{&audit})
	toDebug := tee(bufferSink{&debug})
	toAudit(ctx, api.Remote())
	toDebug(ctx, api.Remote())
	api.Log(ctx, "audit buffer", audit)
	api.Log(ctx, "debug count", cap(debug) > 0)
}
