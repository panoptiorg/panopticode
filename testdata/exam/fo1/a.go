package fo1

import (
	"example.com/exam/api"
)

type cfg struct{ name, token string }
type opt func(*cfg)

func name(n string) opt  { return func(c *cfg) { c.name = n } }
func token(t string) opt { return func(c *cfg) { c.token = t } }

func build(opts ...opt) *cfg {
	c := &cfg{}
	for _, o := range opts {
		o(c)
	}
	return c
}

func T_options() {
	c := build(name("svc"), token(api.Remote()))
	api.Log(nil, "name", c.name)
}
