// Package query turns search filters into SQL text with arguments.
package query

import (
	"strconv"
	"strings"
)

type Builder struct {
	where []string
	args  []any
	order string
}

func (b *Builder) Eq(col string, v any) *Builder {
	b.args = append(b.args, v)
	b.where = append(b.where, col+" = $"+strconv.Itoa(len(b.args)))
	return b
}

func (b *Builder) Like(col, v string) *Builder {
	b.args = append(b.args, "%"+v+"%")
	b.where = append(b.where, col+" ILIKE $"+strconv.Itoa(len(b.args)))
	return b
}

var sortable = map[string]string{"name": "full_name", "date": "created_at"}

func (b *Builder) OrderBy(field string) *Builder {
	col, ok := sortable[field]
	if !ok {
		col = "id"
	}
	b.order = col
	return b
}

func (b *Builder) Build(table string) (string, []any) {
	q := "SELECT * FROM " + table
	if len(b.where) > 0 {
		q += " WHERE " + strings.Join(b.where, " AND ")
	}
	if b.order != "" {
		q += " ORDER BY " + b.order
	}
	return q, b.args
}
