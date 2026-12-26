package pricing2

import (
	"context"
	"fmt"
	"strings"

	"example.com/exam/api"
	"example.com/exam/pricing2/tariff"
)

func TQuoteWithStrategies() {
	ctx := context.Background()
	q := &tariff.Quote{
		Customer: api.Remote(),
		Coupon:   api.Remote(),
		Lines:    []tariff.Line{{SKU: "a1", Title: "desk", Qty: 2, Price: 1500}},
	}
	e := NewEngine(tariff.Flat{Label: "spring", Off: 100}, &tariff.Percent{Code: q.Coupon, Pct: 10})
	e.Price(q)
	api.Log(ctx, "total", q.Total, q.Lines)
	api.Log(ctx, "applied", q.Applied)
	api.Log(ctx, "trace", strings.Join(e.trace, "; "))
}

func TAuditedDecorator() {
	ctx := context.Background()
	var seen []string
	operator := api.Remote()
	q := &tariff.Quote{Customer: api.Remote(), Lines: []tariff.Line{{SKU: "b", Qty: 1, Price: 900}}}
	s := Audited{Strategy: tariff.Flat{Label: "loyal", Off: 50}, Actor: operator, Seen: &seen}
	NewEngine(s).Price(q)
	api.Log(ctx, "audit", seen)
	api.Log(ctx, "applied", q.Applied, q.Total.String())
}

func TBandLookup() {
	ctx := context.Background()
	north := api.Remote()
	bulk := api.Remote()
	t := tariff.Table{Region: north, Bands: []tariff.Band{
		{From: 10, Label: bulk, Pct: 15},
		{From: 0, Label: "retail", Pct: 0},
	}}
	small, _ := t.Pick(3)
	big, ok := t.Pick(12)
	api.Log(ctx, "small order band", small.Label)
	api.Log(ctx, "big order band", big.Label, ok)
	api.Log(ctx, "region", t.Region)
}

type lineError struct {
	line tariff.Line
}

func (e *lineError) Error() string { return fmt.Sprintf("bad quantity for %s", e.line.SKU) }

func validate(lines []tariff.Line) error {
	for i := range lines {
		if lines[i].Qty <= 0 {
			return fmt.Errorf("line %d: %w", i, &lineError{line: lines[i]})
		}
	}
	return nil
}

func TInvalidLineError() {
	ctx := context.Background()
	lines := []tariff.Line{
		{SKU: api.Remote(),
			Title: api.Remote(), Qty: 0},
		{SKU: "ok", Title: api.Remote(), Qty: 1},
	}
	err := validate(lines)
	if err != nil {
		api.Log(ctx, "quote rejected", err.Error())
	}
	api.Log(ctx, "first title", lines[0].Title)
}

type ledger struct {
	entries map[string]tariff.Money
	notes   map[string]string
}

func (l *ledger) add(account string, m tariff.Money, note string) {
	l.entries[account] += m
	l.notes[account] = note
}

func TLedgerPerAccount() {
	ctx := context.Background()
	l := &ledger{entries: map[string]tariff.Money{}, notes: map[string]string{}}
	l.add("retail", 100, api.Remote())
	l.add("wholesale", 700, api.Remote())
	l.add("retail", 25, "manual correction")
	api.Log(ctx, "retail", l.entries["retail"], l.notes["retail"])
	api.Log(ctx, "wholesale", l.entries["wholesale"], l.notes["wholesale"])
}

type priceList[K comparable, V any] struct {
	rows     map[K]V
	fallback V
}

func (p *priceList[K, V]) get(k K) V {
	if v, ok := p.rows[k]; ok {
		return v
	}
	return p.fallback
}

func TGenericPriceList() {
	ctx := context.Background()
	names := &priceList[string, string]{rows: map[string]string{}, fallback: api.Remote()}
	names.rows["sku-1"] = api.Remote()
	amounts := &priceList[string, int]{rows: map[string]int{"sku-1": 40}, fallback: 99}
	api.Log(ctx, "known", names.get("sku-1"), amounts.get("sku-1"))
	api.Log(ctx, "unknown", names.get("sku-2"))
	api.Log(ctx, "amount only", amounts.get("sku-2"))
}

type rounding func(tariff.Money) tariff.Money

func withFloor(floor tariff.Money, reason string, hits *[]string) rounding {
	return func(m tariff.Money) tariff.Money {
		if m < floor {
			*hits = append(*hits, reason)
			return floor
		}
		return m
	}
}

func TFloorRuleClosure() {
	ctx := context.Background()
	var low, high []string
	a := withFloor(500, api.Remote(), &low)
	b := withFloor(10, api.Remote(), &high)
	for _, m := range []tariff.Money{100, 800} {
		api.Log(ctx, "rounded", a(m), b(m))
	}
	api.Log(ctx, "low floor reasons", low)
	api.Log(ctx, "high floor reasons", high)
}

func TQuoteByValueCopy() {
	ctx := context.Background()
	orig := tariff.Quote{Customer: api.Remote(), Lines: []tariff.Line{{SKU: "x", Title: "chair", Qty: 1, Price: 10}}}
	draft := orig
	draft.Customer = "anonymous"
	draft.Coupon = api.Remote()
	draft.Lines[0].Title = api.Remote()
	api.Log(ctx, "draft header", draft.Customer, draft.Coupon)
	api.Log(ctx, "original header", orig.Customer, orig.Coupon)
	api.Log(ctx, "original lines", orig.Lines)
}
