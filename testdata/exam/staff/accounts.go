package staff

import (
	"errors"
	"fmt"
	"strings"

	"example.com/exam/staff/perm"
)

type Account struct {
	Login  string
	Name   string
	Email  string
	Salary string
	Secret string
}

type Card struct {
	Name   string `json:"name"`
	Email  string `json:"email,omitempty"`
	Salary string `json:"salary,omitempty"`
}

func cardFor(a Account, r perm.Role) Card {
	c := Card{Name: a.Name}
	if r.Can(perm.ReadContacts) {
		c.Email = a.Email
	}
	if r.Can(perm.ReadSalary) {
		c.Salary = a.Salary
	}
	return c
}

// String never shows the secret.
func (a Account) String() string {
	return fmt.Sprintf("%s <%s>", a.Login, a.Email)
}

type Directory struct {
	byLogin map[string]*Account
}

func NewDirectory(list ...Account) *Directory {
	d := &Directory{byLogin: map[string]*Account{}}
	for _, a := range list {
		d.byLogin[strings.ToLower(a.Login)] = &a
	}
	return d
}

var ErrUnknown = errors.New("unknown login")

func (d *Directory) Find(login string) (*Account, error) {
	a, ok := d.byLogin[strings.ToLower(login)]
	if !ok {
		return nil, fmt.Errorf("find %q: %w", login, ErrUnknown)
	}
	return a, nil
}
