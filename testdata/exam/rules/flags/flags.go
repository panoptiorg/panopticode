// Package flags holds feature switches with fixed values.
package flags

type Set struct {
	bools   map[string]bool
	strings map[string]string
	tenants map[string]map[string]bool
}

type Option func(*Set)

func Bool(name string, v bool) Option { return func(s *Set) { s.bools[name] = v } }

func Variant(name, v string) Option { return func(s *Set) { s.strings[name] = v } }

func Tenant(tenant, name string, v bool) Option {
	return func(s *Set) {
		if s.tenants[tenant] == nil {
			s.tenants[tenant] = map[string]bool{}
		}
		s.tenants[tenant][name] = v
	}
}

func New(opts ...Option) *Set {
	s := &Set{bools: map[string]bool{}, strings: map[string]string{}, tenants: map[string]map[string]bool{}}
	for _, o := range opts {
		o(s)
	}
	return s
}

func (s *Set) Enabled(name string) bool { return s.bools[name] }

func (s *Set) EnabledFor(tenant, name string) bool {
	if v, ok := s.tenants[tenant][name]; ok {
		return v
	}
	return s.bools[name]
}

func (s *Set) VariantOr(name, fallback string) string {
	if v, ok := s.strings[name]; ok {
		return v
	}
	return fallback
}

// Choose returns the value for the state of a switch.
func Choose[T any](on bool, yes, no T) T {
	if on {
		return yes
	}
	return no
}
