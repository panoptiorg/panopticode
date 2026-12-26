// Package money holds the own types of payments.
package money

import "fmt"

type Amount struct {
	Minor    int64
	Currency string
}

func (a Amount) String() string { return fmt.Sprintf("%d %s", a.Minor, a.Currency) }

type Payer struct {
	Name    string
	Account string
	Phone   string
}

type Payment struct {
	ID      string
	Payer   Payer
	Amount  Amount
	Purpose string
}

type Result struct {
	ProviderID string
	Status     string
	Message    string
}
