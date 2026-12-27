// Package geo is the geocoder client.
package geo

import (
	"context"
	"net/http"
	"net/url"
	"strconv"

	"example.com/exam/maps/httpx"
)

type Client struct {
	base    string
	key     string
	lang    string
	agent   string
	limit   int
	headers http.Header
	http    *http.Client
}

type Option func(*Client)

func WithKey(k string) Option   { return func(c *Client) { c.key = k } }
func WithLang(l string) Option  { return func(c *Client) { c.lang = l } }
func WithAgent(a string) Option { return func(c *Client) { c.agent = a } }
func WithLimit(n int) Option    { return func(c *Client) { c.limit = n } }
func WithHeader(k, v string) Option {
	return func(c *Client) { c.headers.Set(k, v) }
}

func WithTransport(rt http.RoundTripper) Option {
	return func(c *Client) { c.http = &http.Client{Transport: rt} }
}

func New(base string, opts ...Option) *Client {
	c := &Client{base: base, lang: "en", agent: "geo/1", limit: 1, headers: http.Header{}, http: http.DefaultClient}
	for _, o := range opts {
		o(c)
	}
	return c
}

func (c *Client) Agent() string { return c.agent }
func (c *Client) Lang() string  { return c.lang }

// NewRequest builds the geocoding request for an address.
func (c *Client) NewRequest(ctx context.Context, address string) (*http.Request, error) {
	q := url.Values{}
	q.Set("q", address)
	q.Set("lang", c.lang)
	q.Set("limit", strconv.Itoa(c.limit))
	r, err := http.NewRequestWithContext(ctx, http.MethodGet, c.base+"/search?"+q.Encode(), nil)
	if err != nil {
		return nil, err
	}
	for k, v := range c.headers {
		r.Header[k] = v
	}
	r.Header.Set("User-Agent", c.agent)
	if c.key != "" {
		r.Header.Set("Authorization", "Bearer "+c.key)
	}
	return r, nil
}

func (c *Client) Geocode(ctx context.Context, address string) (int, string, error) {
	r, err := c.NewRequest(ctx, address)
	if err != nil {
		return 0, "", err
	}
	return httpx.Do(c.http, r)
}
