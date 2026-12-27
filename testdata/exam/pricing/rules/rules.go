// Package rules holds discount rules.
package rules

import "fmt"

// Price is an amount with its explanation.
type Price struct {
	Amount int
	Label  string
	Source string
}

// Rule changes a price.
type Rule interface {
	Apply(p Price) Price
}

// Percent takes a share off and keeps the campaign name.
type Percent struct {
	Value    int
	Campaign string
}

// Apply implements Rule.
func (r Percent) Apply(p Price) Price {
	p.Amount -= p.Amount * r.Value / 100
	p.Label = fmt.Sprintf("%s (-%d%%)", r.Campaign, r.Value)
	return p
}

// Fixed takes a fixed sum off and does not rename the price.
type Fixed struct {
	Sum    int
	Reason string
}

// Apply implements Rule.
func (r Fixed) Apply(p Price) Price {
	p.Amount -= r.Sum
	return p
}

// Override replaces the price with a partner price.
type Override struct {
	Partner string
	Amount  int
}

// Apply implements Rule.
func (r *Override) Apply(Price) Price {
	return Price{Amount: r.Amount, Label: "partner", Source: r.Partner}
}

// Chain applies rules in order.
func Chain(p Price, list ...Rule) Price {
	for _, r := range list {
		p = r.Apply(p)
	}
	return p
}
