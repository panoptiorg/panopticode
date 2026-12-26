// Package transport calls partner APIs through a chain of wrappers.
package transport

import (
	"context"
	"io"
	"net/http"
	"strings"

	"example.com/exam/api"
	"example.com/exam/transport/chain"
	"example.com/exam/transport/dump"
)

func send(ctx context.Context, rt http.RoundTripper, url, body string) (string, error) {
	req, err := http.NewRequestWithContext(ctx, http.MethodPost, url, strings.NewReader(body))
	if err != nil {
		return "", err
	}
	resp, err := (&http.Client{Transport: rt}).Do(req)
	if err != nil {
		return "", err
	}
	defer resp.Body.Close()
	b, err := io.ReadAll(resp.Body)
	return string(b), err
}

func TStaticHeaderSeen() {
	ctx := context.Background()
	var seen http.Header
	rt := chain.Chain(
		chain.Reply(200, func(*http.Request) string { return "ok" }),
		chain.Header("X-Api-Key", api.Remote()),
		chain.Header("X-Client", "billing"),
		chain.Observe(func(_, _ string, h http.Header) { seen = h }),
	)
	answer, err := send(ctx, rt, "http://partner.local/a", api.Remote())
	api.Log(ctx, "key", "value", seen.Get("X-Api-Key"))
	api.Log(ctx, "client", "value", seen.Get("X-Client"))
	api.Log(ctx, "answer", "body", answer, "err", err)
}

func TContextToken() {
	base := context.Background()
	mine := chain.WithToken(base, api.Remote())
	theirs := chain.WithToken(base, api.Remote())
	rt := chain.Auth(chain.Reply(200, func(r *http.Request) string {
		return r.Header.Get("Authorization")
	}))
	first, _ := send(mine, rt, "http://partner.local/me", "")
	second, _ := send(base, rt, "http://partner.local/anon", "")
	api.Log(theirs, "with token", "echo", first)
	api.Log(base, "without token", "echo", second)
}

func TRawDump() {
	ctx := context.Background()
	store := &dump.Store{}
	answer := api.Remote()
	rt := dump.Recorder{
		Next:  chain.Reply(201, func(*http.Request) string { return answer }),
		Store: store,
	}
	payload := api.Remote()
	_, err := send(ctx, rt, "http://partner.local/orders", payload)
	if err != nil {
		return
	}
	rec := store.Last()
	api.Log(ctx, "raw", "request", rec.Request)
	api.Log(ctx, "raw", "response", rec.Response)
	api.Log(ctx, "raw", "path", rec.Path, "status", rec.Status)
}

func TDumpAuthScrubbed() {
	ctx := chain.WithToken(context.Background(), api.Remote())
	store := &dump.Store{}
	rt := chain.Chain(
		dump.Recorder{Next: chain.Reply(200, func(*http.Request) string { return "{}" }), Store: store},
		chain.Auth,
	)
	rt2 := chain.Auth(dump.Recorder{Next: chain.Reply(200, func(*http.Request) string { return "{}" }), Store: store})
	_, _ = send(ctx, rt2, "http://partner.local/x", "first")
	_, _ = send(ctx, rt, "http://partner.local/y", api.Remote())
	all := store.All()
	for i := range all {
		if all[i].Path == "/x" {
			all[i].Auth = "Bearer ***"
		}
	}
	api.Log(ctx, "scrubbed", "record", all[0])
	api.Log(ctx, "second", "record", all[1])
}

func TObserverSeesURL() {
	ctx := context.Background()
	var lines []string
	note := func(method, url string, _ http.Header) {
		lines = append(lines, method+" "+url)
	}
	rt := chain.Chain(chain.Reply(204, func(*http.Request) string { return "" }), chain.Observe(note))
	account := api.Remote()
	secret := api.Remote()
	_, _ = send(ctx, rt, "http://partner.local/accounts?id="+strings.ReplaceAll(account, " ", "+"), secret)
	api.Log(ctx, "observed", "lines", lines)
	api.Log(ctx, "observed", "count", len(lines), "host", "partner.local")
}

func TErrorBodyWrapped() {
	ctx := context.Background()
	rt := chain.Chain(
		chain.Reply(502, func(r *http.Request) string {
			return "upstream failed for " + r.Header.Get("X-Order")
		}),
		chain.Header("X-Order", api.Remote()),
		chain.Header("X-Operator", "auto"),
	)
	body, err := send(ctx, rt, "http://partner.local/pay", api.Remote())
	api.Log(ctx, "gateway answer", "body", body)
	api.Log(ctx, "gateway error", "err", err)
}

type perHost struct {
	routes   map[string]http.RoundTripper
	fallback http.RoundTripper
}

func (p perHost) RoundTrip(r *http.Request) (*http.Response, error) {
	if rt, ok := p.routes[r.URL.Host]; ok {
		return rt.RoundTrip(r)
	}
	return p.fallback.RoundTrip(r)
}

func constant(text string) http.RoundTripper {
	return chain.Reply(200, func(*http.Request) string { return text })
}

func TRoutesByHost() {
	ctx := context.Background()
	rt := perHost{
		routes: map[string]http.RoundTripper{
			"bank.local": constant(api.Remote()),
			"shop.local": constant(api.Remote()),
		},
		fallback: constant("unknown host"),
	}
	bank, _ := send(ctx, rt, "http://bank.local/", "")
	shop, _ := send(ctx, rt, "http://shop.local/", "")
	other, _ := send(ctx, rt, "http://else.local/", "")
	api.Log(ctx, "bank", "answer", bank)
	api.Log(ctx, "shop", "answer", shop)
	api.Log(ctx, "other", "answer", other)
}

type sizeLimit struct {
	next http.RoundTripper
	on   bool
}

func (s sizeLimit) RoundTrip(r *http.Request) (*http.Response, error) {
	if s.on {
		r = r.Clone(r.Context())
		r.Header.Del("X-Debug")
	}
	return s.next.RoundTrip(r)
}

func TDebugHeaderStripped() {
	ctx := context.Background()
	var kept, stripped http.Header
	echo := func(h *http.Header) http.RoundTripper {
		return chain.Chain(chain.Reply(200, func(*http.Request) string { return "" }),
			chain.Observe(func(_, _ string, got http.Header) { *h = got }))
	}
	debug := api.Remote()
	trace := api.Remote()
	open := chain.Chain(sizeLimit{next: echo(&kept), on: false}, chain.Header("X-Debug", debug))
	closed := chain.Chain(sizeLimit{next: echo(&stripped), on: true}, chain.Header("X-Debug", debug), chain.Header("X-Trace", trace))
	_, _ = send(ctx, open, "http://partner.local/", "")
	_, _ = send(ctx, closed, "http://partner.local/", "")
	api.Log(ctx, "open", "headers", kept)
	api.Log(ctx, "closed", "headers", stripped)
}
