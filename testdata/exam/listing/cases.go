package listing

import (
	"errors"
	"strings"

	"example.com/exam/api"
	"example.com/exam/listing/page"
	"example.com/exam/listing/qb"
)

func TTextAndArgs() {
	owner := api.Remote()
	column := api.Remote()
	q, args := qb.Select("id", "total").From("orders").
		Where("owner = ?", owner).
		OrderBy(column).
		Build()
	api.Log(nil, "query", q)
	api.Log(nil, "args", args...)
}

func TOptionalFilters() {
	search := func(status, city string) (string, []any) {
		return qb.Select("*").From("shops").
			WhereIf("status = ?", status).
			WhereIf("city = ?", city).
			Build()
	}
	q, args := search("", api.Remote())
	api.Log(nil, "by city", q, args)
	_, args = search(api.Remote(), "")
	api.Log(nil, "by status", args)
}

func TClonedBuilder() {
	base := qb.Select("*").From("events").Where("tenant = ?", api.Remote())
	mine := base.Clone().Where("actor = ?", api.Remote())
	theirs := base.Clone().Where("actor = ?", api.Remote())
	_, a := mine.Build()
	api.Log(nil, "mine", a)
	_, b := base.Build()
	api.Log(nil, "base", b)
	_, c := theirs.Build()
	api.Log(nil, "their actor", c[1])
}

func TPages() {
	names := []string{api.Remote(), "bob", "carol"}
	names = append(names, api.Remote())
	first := page.Paginate(names, 0, 2)
	second := page.Paginate(names, 2, 2)
	api.Log(nil, "page one", first.Items, first.Next)
	api.Log(nil, "page two", second.Items, second.Total)
}

func TWalkPages() {
	rows := []string{"a", "b", api.Remote(), "d"}
	fetch := func(off int) page.Page[string] { return page.Paginate(rows, off, 2) }
	header := api.Remote()
	var sizes []int
	page.Walk(fetch, func(n int, items []string) {
		sizes = append(sizes, len(items))
		if n == 1 {
			api.Log(nil, "batch", strings.Join(items, "|"))
		}
	})
	api.Log(nil, "report", header, sizes)
}

func TResultChain() {
	parse := func(s string) (string, error) { return "[" + s + "]", nil }
	reject := func(string) (string, error) { return "", errors.New("rejected by policy") }
	good := page.Then(page.Ok(api.Remote()), parse)
	bad := page.Then(page.Ok(api.Remote()), reject)
	after := page.Then(bad, parse)
	api.Log(nil, "good", good.Value)
	api.Log(nil, "bad", after)
}

func TPartitionResults() {
	results := []page.Result[string]{
		page.Ok(api.Remote()),
		page.Fail[string](errors.New("upstream: " + api.Remote())),
		page.Ok("cached"),
	}
	ok, errs := page.Partition(results)
	api.Log(nil, "succeeded", ok)
	api.Log(nil, "failed", errors.Join(errs...))
}

func TOptions() {
	nick := page.Some(api.Remote())
	title := page.None[string]()
	fallback := api.Remote()
	spare := api.Remote()
	api.Log(nil, "nick", nick.OrElse(spare))
	api.Log(nil, "title", title.OrElse(fallback))
}

type product struct {
	SKU      string
	Supplier string
	Hidden   bool
}

func TMapAndFilter() {
	catalog := []product{
		{SKU: api.Remote(),
			Supplier: api.Remote()},
		{SKU: api.Remote(), Hidden: true},
	}
	visible := page.Filter(catalog, func(p product) bool { return !p.Hidden })
	skus := page.Map(visible, func(p product) string { return p.SKU })
	api.Log(nil, "visible skus", skus)
	api.Log(nil, "all count", len(catalog), page.Map(catalog, func(p product) bool { return p.Hidden }))
}
