// Package card holds card data and the safe ways to print it.
package card

import "fmt"

type Card struct {
	PAN    string
	Holder string
	CVV    string
	Expiry string
}

// String keeps the number and the check code out of the logs.
func (c Card) String() string {
	return fmt.Sprintf("card **** holder=%s exp=%s", c.Holder, c.Expiry)
}

func (c Card) Masked() Card {
	c.PAN = "**** **** **** ****"
	c.CVV = "***"
	return c
}

// Token is a card saved in the vault.
type Token struct {
	Value string
	Last  string
}

func (t *Token) String() string { return "token(hidden)" }
