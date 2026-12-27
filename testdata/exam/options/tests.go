package options

import (
	"context"
	"strings"

	"example.com/exam/api"
	"example.com/exam/options/httpc"
)

func TOptionsSetFields() {
	ctx := context.Background()
	c := httpc.New(
		httpc.WithBaseURL(api.Remote()),
		httpc.WithAPIKey(api.Remote()),
	)
	api.Log(ctx, "base url", c.BaseURL())
	api.Log(ctx, "user agent", c.UserAgent())
}

func TLaterOptionWins() {
	ctx := context.Background()
	c := httpc.New(
		httpc.WithUserAgent(api.Remote()),
		httpc.WithBaseURL("http://inventory"),
		httpc.WithUserAgent("fixed/2"),
		httpc.WithAPIKey(api.Remote()),
	)
	api.Log(ctx, "agent", c.UserAgent())
	api.Log(ctx, "key", c.APIKey())
}

func THeaderOptionsAndPrepare() {
	ctx := context.Background()
	c := httpc.New(
		httpc.WithHeader("X-Trace", api.Remote()),
		httpc.WithHeader("X-Env", "prod"),
		httpc.WithBaseURL(strings.TrimSpace(api.Remote())),
	)
	call := c.Prepare("GET", "/stock")
	api.Log(ctx, "url", call.URL)
	api.Log(ctx, "trace", call.Header["X-Trace"])
	api.Log(ctx, "env", call.Header["X-Env"])
}

func THookRewritesCall() {
	ctx := context.Background()
	var lastURL string
	sign := func(key string) func(*httpc.Call) {
		return func(c *httpc.Call) {
			lastURL = c.URL
			c.Header["Authorization"] = "Key " + key
		}
	}
	c := httpc.New(httpc.WithHook(sign(api.Remote())))
	call := c.Prepare("POST", "/charge?card="+api.Remote())
	api.Log(ctx, "signed with", call.Header["Authorization"])
	api.Log(ctx, "method", call.Method, call.Header["User-Agent"])
	api.Log(ctx, "hook saw", lastURL)
}

func TBuilderFilters() {
	ctx := context.Background()
	q, err := From("orders").
		Where("customer", api.Remote()).
		OrderBy("created").
		Limit(10).
		Comment(api.Remote()).
		Build()
	if err != nil {
		return
	}
	api.Log(ctx, "sql", q.Text())
	api.Log(ctx, "order", q.Order)
}

func TBuilderRejectsEmptyColumn() {
	ctx := context.Background()
	q, err := From("users").
		Where("", api.Remote()).
		Where("region", api.Remote()).
		Build()
	api.Log(ctx, "errors", err)
	api.Log(ctx, "filters", q.Filters)
}

func TImmutableMailBuilder() {
	ctx := context.Background()
	base := Mail{}.WithSubject("Receipt").WithBody(api.Remote())
	first := base.WithTo(api.Remote())
	second := base.WithTo(api.Remote()).WithBody("your order shipped")
	api.Log(ctx, "first", first)
	api.Log(ctx, "second", second)
	api.Log(ctx, "template recipient", base.To)
}

type serverOptions struct {
	name   string
	banner string
	peers  []string
}

type serverOption interface{ apply(*serverOptions) }

type nameOption string

func (n nameOption) apply(o *serverOptions) { o.name = string(n) }

type bannerOption struct{ text string }

func (b bannerOption) apply(o *serverOptions) { o.banner = strings.ToUpper(b.text) }

type peersOption []string

func (p peersOption) apply(o *serverOptions) { o.peers = append(o.peers, p...) }

func newServerOptions(opts ...serverOption) serverOptions {
	var o serverOptions
	for _, opt := range opts {
		opt.apply(&o)
	}
	return o
}

func TInterfaceOptions() {
	ctx := context.Background()
	o := newServerOptions(
		nameOption(api.Remote()),
		bannerOption{text: api.Remote()},
		peersOption{"a:1", api.Remote()},
	)
	api.Log(ctx, "name", o.name)
	api.Log(ctx, "banner", o.banner)
	api.Log(ctx, "first peer", o.peers[0])
	api.Log(ctx, "second peer", o.peers[1])
}

type retryPolicy struct {
	Attempts int
	Label    string
	OnGiveUp func(string)
}

func newPolicy(mods ...func(*retryPolicy)) *retryPolicy {
	p := &retryPolicy{Attempts: 3, Label: "default", OnGiveUp: func(string) {}}
	for _, m := range mods {
		if m != nil {
			m(p)
		}
	}
	return p
}

func TOptionalCallbackInPolicy() {
	ctx := context.Background()
	var lost []string
	p := newPolicy(nil, func(p *retryPolicy) {
		p.OnGiveUp = func(id string) { lost = append(lost, id) }
	})
	quiet := newPolicy(func(p *retryPolicy) { p.Label = api.Remote() })
	p.OnGiveUp(api.Remote())
	quiet.OnGiveUp(api.Remote())
	api.Log(ctx, "lost", lost)
	api.Log(ctx, "labels", p.Label)
	api.Log(ctx, "quiet label", quiet.Label)
}
