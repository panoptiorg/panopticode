// Package key builds idempotency keys of outgoing operations.
package key

import (
	"fmt"
	"strconv"
	"strings"
)

type Parts struct {
	Tenant    string
	Operation string
	Reference string
	Attempt   int
}

// Full keeps every part; two attempts of one operation get two keys.
func (p Parts) Full() string {
	return strings.Join([]string{p.Tenant, p.Operation, p.Reference, strconv.Itoa(p.Attempt)}, "/")
}

// Stable ignores the attempt and the reference.
func (p Parts) Stable() string { return fmt.Sprintf("%s/%s", p.Tenant, p.Operation) }

type Builder struct {
	sb strings.Builder
}

func (b *Builder) Add(s string) *Builder {
	if b.sb.Len() > 0 {
		b.sb.WriteByte(':')
	}
	b.sb.WriteString(s)
	return b
}

func (b *Builder) String() string { return b.sb.String() }
