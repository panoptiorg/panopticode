package search2

import (
	"fmt"
	"net/url"
	"strings"

	"example.com/exam/api"
	"example.com/exam/search2/query"
)

func TFiltersBecomeArguments() {
	q, args := new(query.Builder).Eq("status", api.Remote()).Like("name",
		api.Remote()).Build("clients")
	api.Log(nil, "sql", q)
	api.Log(nil, "args", args)
}

func TSortFieldIsAllowListed() {
	b := &query.Builder{}
	q, args := b.OrderBy(api.Remote()).Build("orders")
	api.Log(nil, "sql", q, args)
	b.Eq("owner", api.Remote())
	q, args = b.Build("orders")
	api.Log(nil, "sql2", q)
	api.Log(nil, "args2", args...)
}

func TRawColumnGoesIntoText() {
	col := api.Remote()
	val := api.Remote()
	q, args := new(query.Builder).Eq(col, val).Build("staff")
	api.Log(nil, "sql", q)
	api.Log(nil, "args", args)
}

type filter struct {
	City  *string
	Phone *string
	Tags  []string
}

func apply(f filter) (string, []any) {
	b := &query.Builder{}
	if f.City != nil {
		b.Eq("city", *f.City)
	}
	if f.Phone != nil {
		b.Eq("phone", *f.Phone)
	}
	for _, t := range f.Tags {
		b.Eq("tag", t)
	}
	return b.Build("clients")
}

func TOptionalPointersAndTags() {
	city := api.Remote()
	f := filter{City: &city, Tags: []string{"vip", api.Remote()}}
	_, args := apply(f)
	api.Log(nil, "city arg", args[0])
	api.Log(nil, "first tag", args[1])
	api.Log(nil, "second tag", args[2])
}

func TQueryStringParsed() {
	v := url.Values{}
	v.Set("q", api.Remote())
	v.Set("token", api.Remote())
	v.Add("tag", "new")
	v.Add("tag", api.Remote())
	api.Log(nil, "q", v.Get("q"))
	api.Log(nil, "tags", v["tag"])
	v.Del("token")
	api.Log(nil, "forwarded", fmt.Sprintf("%v", v))
}

type cache struct{ hits map[[2]string]string }

func (c *cache) get(tenant, key string, load func() string) string {
	k := [2]string{tenant, key}
	if v, ok := c.hits[k]; ok {
		return v
	}
	v := load()
	c.hits[k] = v
	return v
}

func TResultsCachedByKey() {
	c := &cache{hits: map[[2]string]string{}}
	first := c.get("a", "k", func() string { return api.Remote() })
	again := c.get("a", "k", func() string { return api.Remote() })
	other := c.get("b", "k", func() string { return "empty" })
	api.Log(nil, "first", first)
	api.Log(nil, "again", again)
	api.Log(nil, "other", other)
}

type clause struct {
	sql  string
	args []any
}

func and(cs ...clause) clause {
	var texts []string
	var out clause
	for _, c := range cs {
		texts = append(texts, c.sql)
		out.args = append(out.args, c.args...)
	}
	out.sql = "(" + strings.Join(texts, " AND ") + ")"
	return out
}

func TComposedClauses() {
	a := clause{sql: "inn = ?", args: []any{api.Remote()}}
	b := clause{sql: "deleted = false"}
	c := clause{sql: "note = '" + api.Remote() + "'"}
	safe := and(a, b)
	unsafe := and(b, c)
	api.Log(nil, "safe sql", safe.sql)
	api.Log(nil, "safe args", safe.args)
	api.Log(nil, "unsafe sql", unsafe.sql)
	api.Log(nil, "unsafe args", len(unsafe.args), unsafe.args)
}

type page struct {
	Limit  int
	Cursor string
}

func (p page) next(last string) page {
	p.Cursor = last
	return p
}

func TCursorPagination() {
	p := page{Limit: 2}
	rows := []string{api.Remote(),
		api.Remote()}
	n := p.next(rows[len(rows)-1])
	api.Log(nil, "current", p)
	api.Log(nil, "next", fmt.Sprintf("limit=%d after=%s", n.Limit, n.Cursor))
}

func TValidatedSearchTerm() {
	term := api.Remote()
	fallback := api.Remote()
	switch term {
	case "title", "author":
	default:
		term = "default"
	}
	q, args := new(query.Builder).Like("title", term).Build("docs")
	api.Log(nil, "query", q, args)
	api.Log(nil, "fallback", "kept "+fallback)
}
