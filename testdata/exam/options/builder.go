package options

import (
	"errors"
	"fmt"
	"strings"
)

type Query struct {
	Table   string
	Filters []string
	Order   string
	Limit   int
	Comment string
}

type QueryBuilder struct {
	q    Query
	errs []error
}

func From(table string) *QueryBuilder {
	return &QueryBuilder{q: Query{Table: table, Order: "id"}}
}

func (b *QueryBuilder) Where(col, val string) *QueryBuilder {
	if col == "" {
		b.errs = append(b.errs, fmt.Errorf("empty column for value %q", val))
		return b
	}
	b.q.Filters = append(b.q.Filters, col+"="+val)
	return b
}

func (b *QueryBuilder) OrderBy(col string) *QueryBuilder {
	b.q.Order = col
	return b
}

func (b *QueryBuilder) Limit(n int) *QueryBuilder {
	b.q.Limit = n
	return b
}

func (b *QueryBuilder) Comment(c string) *QueryBuilder {
	b.q.Comment = c
	return b
}

func (b *QueryBuilder) Build() (Query, error) {
	return b.q, errors.Join(b.errs...)
}

func (q Query) Text() string {
	return fmt.Sprintf("select * from %s where %s order by %s limit %d", q.Table, strings.Join(q.Filters, " and "), q.Order, q.Limit)
}

// Mail is assembled by an immutable builder: every step returns a copy.
type Mail struct {
	To      string
	Subject string
	Body    string
}

func (m Mail) WithTo(to string) Mail     { m.To = to; return m }
func (m Mail) WithSubject(s string) Mail { m.Subject = s; return m }
func (m Mail) WithBody(body string) Mail { m.Body = body; return m }
