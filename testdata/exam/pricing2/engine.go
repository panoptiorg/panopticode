package pricing2

import (
	"example.com/exam/pricing2/tariff"
)

type Engine struct {
	strategies []tariff.Strategy
	trace      []string
}

func NewEngine(s ...tariff.Strategy) *Engine { return &Engine{strategies: s} }

func (e *Engine) Price(q *tariff.Quote) {
	q.Total = sum(q.Lines)
	for _, s := range e.strategies {
		s.Apply(q)
		q.Applied = append(q.Applied, s.Name())
		e.trace = append(e.trace, s.Name()+" for "+q.Customer)
	}
}

func sum(lines []tariff.Line) (total tariff.Money) {
	for _, l := range lines {
		total += l.Price * tariff.Money(l.Qty)
	}
	return total
}

// Audited wraps a strategy and records who it was applied to.
type Audited struct {
	tariff.Strategy
	Actor string
	Seen  *[]string
}

func (a Audited) Apply(q *tariff.Quote) {
	*a.Seen = append(*a.Seen, a.Actor+" applied "+a.Strategy.Name())
	a.Strategy.Apply(q)
}
