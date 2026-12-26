// Package bank holds accounts, money and the ledger.
package bank

import (
	"errors"
	"fmt"
)

type State int

const (
	Active State = iota
	Frozen
	Closed
)

func (s State) String() string {
	switch s {
	case Active:
		return "active"
	case Frozen:
		return "frozen"
	}
	return "closed"
}

type Money struct {
	Units    int
	Currency string
}

func (m Money) String() string { return fmt.Sprintf("%d %s", m.Units, m.Currency) }

type Account struct {
	Number  string
	Owner   string
	Alias   string
	Balance Money
	State   State
	Reason  string
}

func (a Account) Key() string { return a.Number }

var (
	ErrFrozen = errors.New("account is frozen")
	ErrFunds  = errors.New("insufficient funds")
)

type FundsError struct {
	Account Account
	Need    Money
}

func (e *FundsError) Error() string {
	return fmt.Sprintf("account %s: cannot debit %s", e.Account.Number, e.Need)
}

func (e *FundsError) Is(target error) bool { return target == ErrFunds }

func (a *Account) Debit(m Money) error {
	if a.State != Active {
		return fmt.Errorf("debit %s (%s): %w", a.Number, a.Reason, ErrFrozen)
	}
	if a.Balance.Units < m.Units {
		return &FundsError{Account: *a, Need: m}
	}
	a.Balance.Units -= m.Units
	return nil
}

func (a *Account) Credit(m Money) { a.Balance.Units += m.Units }

type Entry struct {
	From    string
	To      string
	Amount  Money
	Purpose string
}

type Ledger struct {
	entries []Entry
}

func (l *Ledger) Add(e ...Entry) { l.entries = append(l.entries, e...) }

// Of returns the entries that debit or credit the account.
func (l *Ledger) Of(number string) []Entry {
	var out []Entry
	for _, e := range l.entries {
		if e.From == number || e.To == number {
			out = append(out, e)
		}
	}
	return out
}
