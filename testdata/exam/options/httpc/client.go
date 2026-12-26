// Package httpc is a small outbound client configured with functional options.
package httpc

type Client struct {
	baseURL   string
	userAgent string
	apiKey    string
	headers   map[string]string
	hooks     []func(*Call)
}

type Call struct {
	Method string
	URL    string
	Header map[string]string
}

type Option func(*Client)

func WithBaseURL(u string) Option { return func(c *Client) { c.baseURL = u } }

func WithUserAgent(ua string) Option { return func(c *Client) { c.userAgent = ua } }

func WithAPIKey(k string) Option { return func(c *Client) { c.apiKey = k } }

func WithHeader(k, v string) Option {
	return func(c *Client) { c.headers[k] = v }
}

func WithHook(h func(*Call)) Option {
	return func(c *Client) { c.hooks = append(c.hooks, h) }
}

func New(opts ...Option) *Client {
	c := &Client{baseURL: "http://localhost", userAgent: "fb/1", headers: map[string]string{}}
	for _, o := range opts {
		o(c)
	}
	return c
}

func (c *Client) BaseURL() string   { return c.baseURL }
func (c *Client) UserAgent() string { return c.userAgent }
func (c *Client) APIKey() string    { return c.apiKey }

// Prepare builds the call that Do would send.
func (c *Client) Prepare(method, path string) *Call {
	call := &Call{Method: method, URL: c.baseURL + path, Header: map[string]string{"User-Agent": c.userAgent}}
	for k, v := range c.headers {
		call.Header[k] = v
	}
	for _, h := range c.hooks {
		h(call)
	}
	return call
}
