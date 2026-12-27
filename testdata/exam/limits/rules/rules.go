// Package rules is the limit rule table of the payment service.
package rules

import (
	"errors"
	"fmt"
	"slices"
)

type Kind int

const (
	Daily Kind = iota + 1
	Monthly
	Single
)

func (k Kind) String() string {
	return [...]string{"", "daily", "monthly", "single"}[k]
}

type Payment struct {
	Account string
	Payee   string
	Purpose string
	Amount  int
}

type Rule struct {
	Kind    Kind
	Max     int
	Message string
}

type Violation struct {
	Rule    Rule
	Payment Payment
	Over    int
}

type Exceeded struct{ Violations []Violation }

func (e *Exceeded) Error() string {
	msg := ""
	for _, v := range e.Violations {
		msg += fmt.Sprintf("[%s limit: %s, over by %d]", v.Rule.Kind, v.Rule.Message, v.Over)
	}
	return msg
}

var ErrBlocked = errors.New("account blocked")

type Usage struct {
	Spent   map[Kind]int
	Blocked map[string]string
}

type Table []Rule

// Check reports every rule that the payment breaks.
func (t Table) Check(p Payment, u *Usage) error {
	if why, ok := u.Blocked[p.Account]; ok {
		return fmt.Errorf("%w: %s", ErrBlocked, why)
	}
	var found []Violation
	for _, r := range t {
		used := p.Amount
		if r.Kind != Single {
			used += u.Spent[r.Kind]
		}
		if used > r.Max {
			found = append(found, Violation{Rule: r, Payment: p, Over: used - r.Max})
		}
	}
	if len(found) > 0 {
		return &Exceeded{Violations: found}
	}
	return nil
}

func (t Table) Sorted() Table {
	c := slices.Clone(t)
	slices.SortFunc(c, func(a, b Rule) int { return a.Max - b.Max })
	return c
}

func (t Table) Lookup(k Kind) *Rule {
	for i := range t {
		if t[i].Kind == k {
			return &t[i]
		}
	}
	return nil
}
