// Package tariff holds the tariff tables and the pricing strategies.
package tariff

import (
	"fmt"
	"sort"
)

type Money int64

func (m Money) String() string { return fmt.Sprintf("%d.%02d", m/100, m%100) }

type Line struct {
	SKU   string
	Title string
	Qty   int
	Price Money
}

type Quote struct {
	Customer string
	Coupon   string
	Lines    []Line
	Total    Money
	Applied  []string
}

type Strategy interface {
	Name() string
	Apply(q *Quote)
}

type Flat struct {
	Label string
	Off   Money
}

func (f Flat) Name() string { return "flat:" + f.Label }

func (f Flat) Apply(q *Quote) { q.Total -= f.Off }

type Percent struct {
	Code string
	Pct  int
}

func (p *Percent) Name() string { return "percent:" + p.Code }

func (p *Percent) Apply(q *Quote) {
	q.Total -= q.Total * Money(p.Pct) / 100
}

type Band struct {
	From  int
	Label string
	Pct   int
}

type Table struct {
	Region string
	Bands  []Band
}

// Pick returns the last band whose lower bound is not above qty.
func (t Table) Pick(qty int) (Band, bool) {
	bands := append([]Band(nil), t.Bands...)
	sort.Slice(bands, func(i, j int) bool { return bands[i].From < bands[j].From })
	var out Band
	found := false
	for _, b := range bands {
		if qty >= b.From {
			out, found = b, true
		}
	}
	return out, found
}
