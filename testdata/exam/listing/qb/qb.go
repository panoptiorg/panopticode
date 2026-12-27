// Package qb builds queries and keeps the arguments apart from the text.
package qb

import (
	"slices"
	"strings"
)

type Builder struct {
	table string
	cols  []string
	where []string
	args  []any
	order string
}

func Select(cols ...string) *Builder { return &Builder{cols: cols} }

func (b *Builder) From(t string) *Builder { b.table = t; return b }

func (b *Builder) Where(cond string, args ...any) *Builder {
	b.where = append(b.where, cond)
	b.args = append(b.args, args...)
	return b
}

// WhereIf adds the condition only for a non-empty value.
func (b *Builder) WhereIf(cond, value string) *Builder {
	if value == "" {
		return b
	}
	return b.Where(cond, value)
}

func (b *Builder) OrderBy(col string) *Builder { b.order = col; return b }

func (b *Builder) Clone() *Builder {
	c := *b
	c.where = slices.Clone(b.where)
	c.args = slices.Clone(b.args)
	return &c
}

func (b *Builder) Build() (string, []any) {
	var sb strings.Builder
	sb.WriteString("SELECT " + strings.Join(b.cols, ", ") + " FROM " + b.table)
	if len(b.where) > 0 {
		sb.WriteString(" WHERE " + strings.Join(b.where, " AND "))
	}
	if b.order != "" {
		sb.WriteString(" ORDER BY " + b.order)
	}
	return sb.String(), b.args
}
