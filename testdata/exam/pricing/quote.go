package pricing

import (
	"context"
	"errors"
	"fmt"

	"example.com/exam/api"
)

type quote struct {
	SKU      string
	Currency string
	Coupon   string
	Comment  string
}

type quoteBuilder struct {
	q quote
}

func newQuote(sku string) *quoteBuilder {
	return &quoteBuilder{q: quote{SKU: sku, Currency: "RUB"}}
}

func (b *quoteBuilder) coupon(c string) *quoteBuilder {
	b.q.Coupon = c
	return b
}

func (b *quoteBuilder) comment(c string) *quoteBuilder {
	b.q.Comment = c
	return b
}

func (b *quoteBuilder) build() quote { return b.q }

// TQuoteBuilder fills a request step by step.
func TQuoteBuilder() {
	q := newQuote(api.Remote()).
		coupon(api.Remote()).
		comment(api.Remote()).
		comment("auto").
		build()
	api.Log(context.Background(), "quote", "sku", q.SKU, "currency", q.Currency)
	api.Log(context.Background(), "coupon", q.Coupon)
	api.Log(context.Background(), "comment", q.Comment)
}

type couponError struct {
	Code   string
	Reason string
}

func (e *couponError) Error() string { return "coupon rejected: " + e.Reason }

func checkCoupon(code string, expired bool) error {
	if expired {
		return &couponError{Code: code, Reason: "expired"}
	}
	return nil
}

// TCouponError unwraps the typed error and answers with its parts.
func TCouponError() {
	err := checkCoupon(api.Remote(), true)
	wrapped := fmt.Errorf("apply coupon for %s: %w", api.Remote(), err)
	var ce *couponError
	if errors.As(wrapped, &ce) {
		api.Log(context.Background(), "rejected code", ce.Code)
		api.Log(context.Background(), "rejected reason", ce.Reason)
	}
	api.Log(context.Background(), "chain", wrapped.Error())
}

type money[T ~int | ~int64] struct {
	Value T
	Note  string
}

func sum[T ~int | ~int64](items []money[T]) money[T] {
	var total money[T]
	for _, it := range items {
		total.Value += it.Value
		if it.Value < 0 {
			total.Note = it.Note
		}
	}
	return total
}

// TTotalKeepsDiscountNote carries only the note of the negative line.
func TTotalKeepsDiscountNote() {
	lines := []money[int]{
		{Value: 100, Note: api.Remote()},
		{Value: -10, Note: api.Remote()},
	}
	total := sum(lines)
	api.Log(context.Background(), "total", total)
	api.Log(context.Background(), "first line", lines[0].Value, "sum", total.Value)
}

type tariff struct {
	Name  string
	Owner string
}

type tariffTable struct {
	byRegion map[string]tariff
	def      tariff
}

func (t *tariffTable) lookup(region string) tariff {
	if v, ok := t.byRegion[region]; ok {
		return v
	}
	return t.def
}

func (t *tariffTable) setDefault(v tariff) { t.def = v }

// TTariffDefault reads a known and an unknown region.
func TTariffDefault() {
	table := &tariffTable{byRegion: map[string]tariff{
		"msk": {Name: "city", Owner: api.Remote()},
	}}
	table.setDefault(tariff{Name: api.Remote()})
	known := table.lookup("msk")
	other := table.lookup("spb")
	api.Log(context.Background(), "msk tariff", known.Name)
	api.Log(context.Background(), "msk owner", known.Owner)
	api.Log(context.Background(), "spb tariff", other.Name)
	api.Log(context.Background(), "spb owner", other.Owner)
}
