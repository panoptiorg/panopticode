package settings

import "fmt"

type Retry struct {
	Attempts int
	Reason   string
}

type Config struct {
	Endpoint string
	Token    string
	Owner    string
	Retry    *Retry
	Headers  map[string]string
}

// Merge fills the empty fields of c with the values of def.
func Merge(c, def Config) Config {
	if c.Endpoint == "" {
		c.Endpoint = def.Endpoint
	}
	if c.Token == "" {
		c.Token = def.Token
	}
	if c.Owner == "" {
		c.Owner = def.Owner
	}
	if c.Retry == nil {
		c.Retry = def.Retry
	}
	merged := map[string]string{}
	for k, v := range def.Headers {
		merged[k] = v
	}
	for k, v := range c.Headers {
		merged[k] = v
	}
	c.Headers = merged
	return c
}

type Option func(*Config)

func WithOwner(o string) Option { return func(c *Config) { c.Owner = o } }

func WithHeader(k, v string) Option {
	return func(c *Config) {
		if c.Headers == nil {
			c.Headers = make(map[string]string)
		}
		c.Headers[k] = v
	}
}

func Build(opts ...Option) *Config {
	c := &Config{Endpoint: "https://internal"}
	for _, o := range opts {
		o(c)
	}
	return c
}

// Redacted is safe to print.
type Redacted Config

func (c Config) String() string {
	return fmt.Sprintf("endpoint=%s owner=%s", c.Endpoint, c.Owner)
}
