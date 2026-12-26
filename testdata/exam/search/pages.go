package search

import (
	"context"
	"fmt"

	"example.com/exam/api"
)

// TVisibleOnly drops the hidden offer.
func TVisibleOnly() {
	list := []Offer{
		{Title: api.Remote(), Hidden: true},
		{
			Title:  api.Remote(),
			Seller: api.Remote(),
		},
	}
	shown := Visible(list)
	api.Log(context.Background(), "titles", Titles(shown))
	api.Log(context.Background(), "hidden count", len(list)-len(shown))
}

// TSecondPage shows only the elements of one page.
func TSecondPage() {
	names := []string{
		api.Remote(), "b",
		api.Remote(), "d",
		api.Remote()}
	page, next := Paginate(names, 1, 2)
	api.Log(context.Background(), "page", page)
	api.Log(context.Background(), "next", next)
}

// TCheapestFirst reorders by price and keeps the source list as it was.
func TCheapestFirst() {
	list := []Offer{
		{Seller: api.Remote(), Price: 30},
		{Seller: api.Remote(), Price: 10},
		{Seller: api.Remote(), Price: 20},
	}
	sorted := Cheapest(list)
	api.Log(context.Background(), "best", sorted[0].Seller)
	api.Log(context.Background(), "listed first", list[0].Seller)
}

// TSellerColumn maps offers to their sellers.
func TSellerColumn() {
	list := []Offer{{
		Seller: api.Remote(),
		Region: api.Remote(),
		Title:  api.Remote(),
	}}
	sellers := Map(list, func(o Offer) string { return o.Seller })
	lengths := Map(list, func(o Offer) int { return o.Price })
	api.Log(context.Background(), "sellers", sellers)
	api.Log(context.Background(), "prices", lengths)
}

// TFacets counts offers by region.
func TFacets() {
	region := api.Remote()
	list := []Offer{
		{Region: region, Seller: api.Remote()},
		{Region: region, Seller: api.Remote()},
		{Region: "south"},
	}
	count := map[string]int{}
	for _, o := range list {
		count[o.Region]++
	}
	api.Log(context.Background(), "facets", count)
	api.Log(context.Background(), "south", count["south"])
}

type queryParams struct {
	text    string
	seller  string
	session string
	limit   int
}

func (q queryParams) String() string {
	return fmt.Sprintf("text=%q limit=%d", q.text, q.limit)
}

type queryOption func(*queryParams)

func bySeller(s string) queryOption { return func(q *queryParams) { q.seller = s } }

func bySession(s string) queryOption { return func(q *queryParams) { q.session = s } }

func newQuery(text string, opts ...queryOption) *queryParams {
	q := &queryParams{text: text, limit: 20}
	for _, opt := range opts {
		opt(q)
	}
	return q
}

// TQueryString prints the query without seller and session.
func TQueryString() {
	q := newQuery(
		api.Remote(), bySeller(
			api.Remote()), bySession(
			api.Remote()))
	api.Log(context.Background(), "query", q)
	api.Log(context.Background(), "seller filter", q.seller)
}

type cursor struct {
	list []Offer
	pos  int
}

func (c *cursor) next() (Offer, bool) {
	if c.pos >= len(c.list) {
		return Offer{}, false
	}
	o := c.list[c.pos]
	c.pos++
	return o, true
}

// TCursorWalk reads two elements one by one.
func TCursorWalk() {
	c := &cursor{list: []Offer{
		{SKU: api.Remote()},
		{SKU: api.Remote()},
	}}
	a, _ := c.next()
	api.Log(context.Background(), "first", a.SKU)
	b, _ := c.next()
	api.Log(context.Background(), "second", b.SKU)
	rest, more := c.next()
	api.Log(context.Background(), "rest", rest, more)
}

type index struct {
	byTitle map[string][]Offer
}

func (ix *index) put(o Offer) {
	if ix.byTitle == nil {
		ix.byTitle = make(map[string][]Offer)
	}
	ix.byTitle[o.Title] = append(ix.byTitle[o.Title], o)
}

// TIndexByTitle looks up one bucket of the index.
func TIndexByTitle() {
	var ix index
	ix.put(Offer{Title: "phone", Seller: api.Remote()})
	ix.put(Offer{Title: "case", Seller: api.Remote()})
	ix.put(Offer{Title: "phone", Seller: api.Remote()})
	api.Log(context.Background(), "phones", ix.byTitle["phone"])
	api.Log(context.Background(), "cases", ix.byTitle["case"])
}
