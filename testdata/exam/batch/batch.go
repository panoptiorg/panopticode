package batch

import (
	"maps"
	"slices"
	"sort"
	"strings"

	"example.com/exam/api"
)

type order struct {
	ID       string
	Customer string
	Note     string
	Total    int
}

type customer struct {
	ID    string
	Email string
	Name  string
}

type row struct {
	Order string
	Email string
}

func joinOrders(orders []order, customers []customer) []row {
	byID := make(map[string]customer, len(customers))
	for _, c := range customers {
		byID[c.ID] = c
	}
	var out []row
	for _, o := range orders {
		c, ok := byID[o.Customer]
		if !ok {
			continue
		}
		out = append(out, row{Order: o.ID, Email: c.Email})
	}
	return out
}

func TJoinOrdersCustomers() {
	orders := []order{{ID: api.Remote(), Customer: "c1",
		Note: api.Remote()}}
	customers := []customer{
		{ID: "c1", Email: api.Remote(),
			Name: api.Remote()},
	}
	rows := joinOrders(orders, customers)
	api.Log(nil, "joined", rows)
}

func chunk[T any](in []T, n int) [][]T {
	var out [][]T
	for n < len(in) {
		in, out = in[n:], append(out, in[:n:n])
	}
	return append(out, in)
}

func TChunkedInsert() {
	ids := []string{
		"a",
		"b",
		api.Remote(),
		"d",
		api.Remote(),
	}
	parts := chunk(ids, 2)
	api.Log(nil, "batch zero", parts[0])
	api.Log(nil, "batch one", parts[1])
	api.Log(nil, "batch two", parts[2])
}

type event struct {
	tenant string
	text   string
}

func groupByTenant(events []event) map[string][]string {
	g := map[string][]string{}
	for _, e := range events {
		g[e.tenant] = append(g[e.tenant], e.text)
	}
	return g
}

func TGroupByTenant() {
	g := groupByTenant([]event{
		{"acme", api.Remote()},
		{"globex", api.Remote()},
		{"acme", "heartbeat"},
	})
	for _, tenant := range slices.Sorted(maps.Keys(g)) {
		if tenant == "acme" {
			api.Log(nil, "acme batch", strings.Join(g[tenant], ","))
		}
	}
	api.Log(nil, "tenants", slices.Sorted(maps.Keys(g)))
}

func TMergeSettings() {
	defaults := map[string]string{"channel": "email", "sign": "team"}
	user := map[string]string{"sign": api.Remote(),
		"phone": api.Remote()}
	merged := maps.Clone(defaults)
	maps.Copy(merged, user)
	api.Log(nil, "channel", merged["channel"])
	api.Log(nil, "sign", merged["sign"])
	api.Log(nil, "defaults", defaults)
}

func TDeleteSensitive() {
	attrs := map[string]string{
		"city":     api.Remote(),
		"passport": api.Remote(),
		"ssn":      api.Remote(),
	}
	sensitive := []string{"passport", "ssn"}
	maps.DeleteFunc(attrs, func(k, _ string) bool { return slices.Contains(sensitive, k) })
	api.Log(nil, "exported attributes", attrs)
}

type accumulator struct {
	buf     []string
	limit   int
	flushed [][]string
}

func (a *accumulator) add(s string) {
	a.buf = append(a.buf, s)
	if len(a.buf) == a.limit {
		a.flush()
	}
}

func (a *accumulator) flush() {
	if len(a.buf) == 0 {
		return
	}
	a.flushed = append(a.flushed, slices.Clone(a.buf))
	a.buf = a.buf[:0]
}

func TFlushOnLimit() {
	a := &accumulator{limit: 2}
	a.add(api.Remote())
	a.add("tick")
	a.add("tock")
	a.add("tack")
	a.add(api.Remote())
	a.flush()
	api.Log(nil, "first flush", a.flushed[0])
	api.Log(nil, "second flush", a.flushed[1])
	api.Log(nil, "third flush", a.flushed[2])
}

type product struct {
	SKU   string
	Title string
	Price int
}

func TSortByPrice() {
	items := []product{
		{SKU: "s1", Title: api.Remote(), Price: 300},
		{SKU: "s2", Title: api.Remote(), Price: 100},
		{SKU: "s3", Title: "gift card", Price: 200},
	}
	sort.Slice(items, func(i, j int) bool { return items[i].Price < items[j].Price })
	api.Log(nil, "cheapest", items[0].Title)
	api.Log(nil, "middle", items[1].Title)
	api.Log(nil, "dearest sku", items[2].SKU)
}

func TDedupeKeepsFirst() {
	seen := map[string]order{}
	incoming := []order{
		{ID: "1", Note: api.Remote()},
		{ID: "1", Note: api.Remote()},
		{ID: "2", Note: api.Remote()},
	}
	for _, o := range incoming {
		if _, dup := seen[o.ID]; dup {
			continue
		}
		seen[o.ID] = o
	}
	api.Log(nil, "order one", seen["1"].Note)
	api.Log(nil, "order two", seen["2"])
}

type invoice struct {
	Number string
	Lines  []line
}

type line struct {
	Desc string
	SKU  string
}

func (i invoice) skus() []string {
	out := make([]string, 0, len(i.Lines))
	for _, l := range i.Lines {
		out = append(out, l.SKU)
	}
	return out
}

func TFlattenInvoiceLines() {
	invoices := []invoice{
		{Number: api.Remote(),
			Lines: []line{{Desc: api.Remote(), SKU: "x1"}}},
		{Number: "n2", Lines: []line{{Desc: "fee", SKU: api.Remote()}}},
	}
	var skus []string
	var descs []string
	for _, inv := range invoices {
		skus = append(skus, inv.skus()...)
		for _, l := range inv.Lines {
			descs = append(descs, l.Desc)
		}
	}
	api.Log(nil, "skus", skus)
	api.Log(nil, "descriptions", strings.Join(descs, " | "))
}

func TFilterInPlace() {
	msgs := []event{
		{tenant: "internal", text: api.Remote()},
		{tenant: "external", text: api.Remote()},
	}
	external := slices.DeleteFunc(slices.Clone(msgs), func(e event) bool { return e.tenant == "internal" })
	api.Log(nil, "external only", external)
	i := slices.IndexFunc(msgs, func(e event) bool { return e.tenant == "internal" })
	api.Log(nil, "internal", msgs[i].text)
}
