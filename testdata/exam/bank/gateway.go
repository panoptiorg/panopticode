// Package bank routes payments to acquiring providers.
package bank

import (
	"context"
	"fmt"

	"example.com/exam/bank/money"
)

type Provider interface {
	Name() string
	Charge(ctx context.Context, p money.Payment) (money.Result, error)
}

type Gateway struct {
	providers map[string]Provider
	order     []string
}

func NewGateway(ps ...Provider) *Gateway {
	g := &Gateway{providers: map[string]Provider{}}
	for _, p := range ps {
		g.providers[p.Name()] = p
		g.order = append(g.order, p.Name())
	}
	return g
}

func (g *Gateway) Charge(ctx context.Context, name string, p money.Payment) (money.Result, error) {
	pr, ok := g.providers[name]
	if !ok {
		return money.Result{}, fmt.Errorf("unknown provider %q", name)
	}
	return pr.Charge(ctx, p)
}

// First returns the first configured provider that accepts the payment.
func (g *Gateway) First(ctx context.Context, p money.Payment) (money.Result, string, error) {
	var last error
	for _, n := range g.order {
		res, err := g.providers[n].Charge(ctx, p)
		if err == nil {
			return res, n, nil
		}
		last = fmt.Errorf("provider %s: %w (%s)", n, err, res.Message)
	}
	return money.Result{}, "", last
}
