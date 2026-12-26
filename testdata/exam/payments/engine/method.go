// Package engine routes a payment to its method and records the result.
package engine

import (
	"errors"
	"fmt"
	"strings"

	"example.com/exam/payments/card"
)

type Method interface {
	Kind() string
}

type ByCard struct{ Card card.Card }

type ByPhone struct {
	Phone string
	Bank  string
}

type ByPurset struct {
	PursetID string
	Owner    string
}

func (ByCard) Kind() string   { return "card" }
func (ByPhone) Kind() string  { return "phone" }
func (ByPurset) Kind() string { return "purset" }

// Describe gives the text of a method for the statement line.
func Describe(m Method) string {
	switch v := m.(type) {
	case ByCard:
		return "card of " + v.Card.Holder
	case ByPhone:
		return "transfer via " + v.Bank
	case ByPurset:
		return "purset " + v.PursetID
	default:
		return "unknown"
	}
}

type Request struct {
	Key    string
	Amount int
	Method Method
	Note   string
}

type Receipt struct {
	Key         string
	Description string
	Total       int
}

var ErrDuplicate = errors.New("duplicate request")

type Processor struct {
	seen  map[string]Receipt
	fee   func(int) int
	hooks []func(Receipt)
}

type Option func(*Processor)

func WithFee(f func(int) int) Option { return func(p *Processor) { p.fee = f } }

func WithHook(h func(Receipt)) Option {
	return func(p *Processor) { p.hooks = append(p.hooks, h) }
}

func NewProcessor(opts ...Option) *Processor {
	p := &Processor{seen: map[string]Receipt{}, fee: func(int) int { return 0 }}
	for _, o := range opts {
		o(p)
	}
	return p
}

func (p *Processor) Process(r Request) (Receipt, error) {
	if old, ok := p.seen[r.Key]; ok {
		return old, fmt.Errorf("process %s: %w", r.Key, ErrDuplicate)
	}
	rec := Receipt{Key: r.Key, Description: Describe(r.Method), Total: r.Amount + p.fee(r.Amount)}
	p.seen[r.Key] = rec
	for _, h := range p.hooks {
		h(rec)
	}
	return rec, nil
}

// Validate collects every problem of a request.
func Validate(r Request) error {
	var errs []error
	if r.Amount <= 0 {
		errs = append(errs, fmt.Errorf("amount %d of request %q", r.Amount, r.Key))
	}
	switch m := r.Method.(type) {
	case ByPhone:
		if !strings.HasPrefix(m.Bank, "bank:") {
			errs = append(errs, fmt.Errorf("unknown bank %q", m.Bank))
		}
	case ByPurset:
		if m.Owner == "" {
			errs = append(errs, errors.New("purset without owner"))
		}
	}
	return errors.Join(errs...)
}
