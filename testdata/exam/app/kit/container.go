// Package kit is the application skeleton that the services share.
package kit

import "sort"

type Container struct {
	items map[string]any
}

func NewContainer() *Container { return &Container{items: map[string]any{}} }

func Provide[T any](c *Container, name string, v T) { c.items[name] = v }

func Resolve[T any](c *Container, name string) (T, bool) {
	v, ok := c.items[name].(T)
	return v, ok
}

func MustResolve[T any](c *Container, name string) T {
	v, ok := Resolve[T](c, name)
	if !ok {
		panic("kit: missing dependency " + name)
	}
	return v
}

// Decorate replaces a dependency with a wrapper around it.
func Decorate[T any](c *Container, name string, wrap func(T) T) {
	Provide(c, name, wrap(MustResolve[T](c, name)))
}

func (c *Container) Names() []string {
	out := make([]string, 0, len(c.items))
	for k := range c.items {
		out = append(out, k)
	}
	sort.Strings(out)
	return out
}
