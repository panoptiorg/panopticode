// Package chain composes small round trippers around a client.
package chain

import (
	"context"
	"io"
	"net/http"
	"strings"
)

type RoundTripFunc func(*http.Request) (*http.Response, error)

func (f RoundTripFunc) RoundTrip(r *http.Request) (*http.Response, error) { return f(r) }

type Middleware func(http.RoundTripper) http.RoundTripper

// Chain applies the middlewares so that the first one is the outermost.
func Chain(base http.RoundTripper, mws ...Middleware) http.RoundTripper {
	for i := len(mws) - 1; i >= 0; i-- {
		base = mws[i](base)
	}
	return base
}

func Header(name, value string) Middleware {
	return func(next http.RoundTripper) http.RoundTripper {
		return RoundTripFunc(func(r *http.Request) (*http.Response, error) {
			c := r.Clone(r.Context())
			c.Header.Set(name, value)
			return next.RoundTrip(c)
		})
	}
}

type tokenKey struct{}

func WithToken(ctx context.Context, token string) context.Context {
	return context.WithValue(ctx, tokenKey{}, token)
}

// Auth takes the token of the call from the context.
func Auth(next http.RoundTripper) http.RoundTripper {
	return RoundTripFunc(func(r *http.Request) (*http.Response, error) {
		if t, ok := r.Context().Value(tokenKey{}).(string); ok {
			r = r.Clone(r.Context())
			r.Header.Set("Authorization", "Bearer "+t)
		}
		return next.RoundTrip(r)
	})
}

// Observe tells the callback about every request before it leaves.
func Observe(fn func(method, url string, h http.Header)) Middleware {
	return func(next http.RoundTripper) http.RoundTripper {
		return RoundTripFunc(func(r *http.Request) (*http.Response, error) {
			fn(r.Method, r.URL.String(), r.Header.Clone())
			return next.RoundTrip(r)
		})
	}
}

// Reply answers every request with the given text.
func Reply(status int, body func(*http.Request) string) http.RoundTripper {
	return RoundTripFunc(func(r *http.Request) (*http.Response, error) {
		return &http.Response{
			StatusCode: status,
			Header:     http.Header{},
			Body:       io.NopCloser(strings.NewReader(body(r))),
			Request:    r,
		}, nil
	})
}
