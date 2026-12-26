// Package rc carries the identity of a request through a context.
package rc

import "context"

type Info struct {
	UserID string
	Trace  string
	Lang   string
}

type key struct{}

func With(ctx context.Context, i Info) context.Context {
	return context.WithValue(ctx, key{}, i)
}

func From(ctx context.Context) Info {
	i, _ := ctx.Value(key{}).(Info)
	return i
}

func WithLang(ctx context.Context, lang string) context.Context {
	i := From(ctx)
	i.Lang = lang
	return With(ctx, i)
}

type valueKey string

func Set(ctx context.Context, name, value string) context.Context {
	return context.WithValue(ctx, valueKey(name), value)
}

func Value(ctx context.Context, name string) string {
	s, _ := ctx.Value(valueKey(name)).(string)
	return s
}
