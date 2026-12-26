package limits

import (
	"context"
	"errors"
	"fmt"
	"strings"

	"example.com/exam/api"
	"example.com/exam/limits/rules"
)

func TViolationMessages() {
	ctx := context.Background()
	table := rules.Table{
		{Kind: rules.Single, Max: 100, Message: api.Remote()},
		{Kind: rules.Daily, Max: 10000, Message: api.Remote()},
	}
	p := rules.Payment{Account: "40817", Amount: 500}
	err := table.Check(p, &rules.Usage{})
	api.Log(ctx, "check", err)
}

func TViolationKeepsPayment() {
	ctx := context.Background()
	table := rules.Table{{Kind: rules.Single, Max: 1, Message: "too large"}}
	p := rules.Payment{
		Account: api.Remote(),
		Payee:   api.Remote(),
		Purpose: api.Remote(),
		Amount:  5,
	}
	err := table.Check(p, &rules.Usage{})
	var ex *rules.Exceeded
	if errors.As(err, &ex) {
		v := ex.Violations[0]
		api.Log(ctx, "text", ex.Error())
		api.Log(ctx, "payee", v.Payment.Payee)
		api.Log(ctx, "purpose", v.Payment.Purpose, v.Over)
	}
}

func TBlockedAccount() {
	ctx := context.Background()
	u := &rules.Usage{Blocked: map[string]string{
		"a-1": api.Remote(),
		"a-2": api.Remote(),
	}}
	var table rules.Table
	err := table.Check(rules.Payment{Account: "a-2"}, u)
	if errors.Is(err, rules.ErrBlocked) {
		api.Log(ctx, "blocked", err)
	}
	api.Log(ctx, "free account", table.Check(rules.Payment{Account: "a-3"}, u))
}

func TSortedCopyKeepsOrder() {
	ctx := context.Background()
	table := rules.Table{
		{Kind: rules.Monthly, Max: 900, Message: api.Remote()},
		{Kind: rules.Daily, Max: 100, Message: api.Remote()},
	}
	sorted := table.Sorted()
	api.Log(ctx, "tightest", sorted[0].Message, sorted[0].Kind)
	api.Log(ctx, "declared first", table[0].Message)
}

func TLookupPointerUpdate() {
	ctx := context.Background()
	table := rules.Table{
		{Kind: rules.Daily, Max: 1, Message: "default"},
		{Kind: rules.Monthly, Max: 2, Message: "default"},
	}
	if r := table.Lookup(rules.Daily); r != nil {
		r.Message = api.Remote()
	}
	m := table[1]
	m.Message = api.Remote()
	api.Log(ctx, "daily", table[0])
	api.Log(ctx, "monthly", table[1])
	api.Log(ctx, "local copy", m.Message)
	api.Log(ctx, "single missing", table.Lookup(rules.Single) == nil)
}

type totals struct {
	count  int
	sum    int
	payees []string
	last   string
}

func TBatchTotalsWithLabels() {
	ctx := context.Background()
	batch := []rules.Payment{
		{Payee: api.Remote(), Amount: 10, Purpose: "rent"},
		{Payee: api.Remote(), Amount: 9000, Purpose: api.Remote()},
		{Payee: api.Remote(), Amount: 20, Purpose: "fee"},
	}
	var ok, held totals
	table := rules.Table{{Kind: rules.Single, Max: 100, Message: "hold"}}
next:
	for _, p := range batch {
		for _, r := range table {
			if p.Amount > r.Max {
				held.count++
				held.sum += p.Amount
				held.last = p.Purpose
				continue next
			}
		}
		ok.count++
		ok.sum += p.Amount
		ok.payees = append(ok.payees, p.Payee)
	}
	api.Log(ctx, "accepted", ok.count, ok.sum, ok.payees)
	api.Log(ctx, "held", held.count, held.sum, held.last)
}

type checker interface {
	check(amount int) (string, bool)
}

type threshold struct {
	max  int
	note string
}

func (t threshold) check(a int) (string, bool) {
	if a > t.max {
		return t.note, false
	}
	return "", true
}

type counting struct {
	inner    checker
	rejected []string
}

func (c *counting) check(a int) (string, bool) {
	note, ok := c.inner.check(a)
	if !ok {
		c.rejected = append(c.rejected, fmt.Sprintf("%d: %s", a, note))
	}
	return note, ok
}

func TCountingDecorator() {
	ctx := context.Background()
	strict := &counting{inner: threshold{max: 10, note: api.Remote()}}
	lax := &counting{inner: threshold{max: 1000, note: api.Remote()}}
	for _, c := range []checker{strict, lax} {
		c.check(50)
	}
	api.Log(ctx, "strict", strict.rejected)
	api.Log(ctx, "lax", lax.rejected)
}

type number interface{ ~int | ~int64 }

type tally[T number] struct {
	total T
	names []string
}

func (t *tally[T]) add(name string, v T) {
	t.names = append(t.names, name)
	t.total += v
}

func TGenericTally() {
	ctx := context.Background()
	var cards, cash tally[int]
	cards.add(api.Remote(), 5)
	cash.add(api.Remote(), 7)
	cards.add("terminal", 1)
	api.Log(ctx, "cards", strings.Join(cards.names, ", "), cards.total)
	api.Log(ctx, "cash total", cash.total)
}
