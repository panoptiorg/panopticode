// Package model describes the customer and its public and stored forms.
package model

import (
	"encoding/json"
	"strings"
)

// Phone prints itself masked wherever it is encoded as JSON.
type Phone string

func (p Phone) MarshalJSON() ([]byte, error) {
	if p == "" {
		return []byte(`""`), nil
	}
	return []byte(`"+7 *** ***"`), nil
}

type Passport struct {
	Series string `json:"series"`
	Number string `json:"number"`
}

type Customer struct {
	ID       string    `json:"id"`
	Name     string    `json:"name"`
	Email    string    `json:"email,omitempty"`
	Phone    Phone     `json:"phone"`
	Password string    `json:"-"`
	Passport *Passport `json:"passport,omitempty"`
	Tags     []string  `json:"tags,omitempty"`
}

// Public drops everything a partner must not see.
func (c Customer) Public() Customer {
	c.Email = ""
	c.Passport = nil
	c.Password = ""
	return c
}

func (c Customer) JSON() string {
	b, err := json.Marshal(c)
	if err != nil {
		return err.Error()
	}
	return string(b)
}

func NormalizeEmail(e string) string { return strings.ToLower(strings.TrimSpace(e)) }
