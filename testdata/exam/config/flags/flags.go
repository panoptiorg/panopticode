// Package flags holds the feature flags of a service. The values are fixed at
// build time.
package flags

const AuditPayloads = false

const VerboseErrors = true

type Set map[string]bool

func Defaults() Set {
	return Set{"checkout.v2": true, "search.debug": false}
}

func (s Set) Enabled(name string) bool { return s[name] }
