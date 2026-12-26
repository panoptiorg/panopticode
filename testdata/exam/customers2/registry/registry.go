// Package registry stores customers and finds them.
package registry

import (
	"errors"
	"fmt"

	"example.com/exam/customers2/model"
)

var ErrUnknown = errors.New("unknown customer")

type Registry struct {
	rows    []*model.Customer
	byEmail map[string]*model.Customer
}

func New() *Registry { return &Registry{byEmail: map[string]*model.Customer{}} }

func (r *Registry) Add(c model.Customer) *model.Customer {
	p := &c
	r.rows = append(r.rows, p)
	if c.Email != "" {
		r.byEmail[c.Email] = p
	}
	return p
}

func (r *Registry) ByEmail(email string) (*model.Customer, error) {
	c, ok := r.byEmail[model.NormalizeEmail(email)]
	if !ok {
		return nil, fmt.Errorf("lookup %q: %w", email, ErrUnknown)
	}
	return c, nil
}

func (r *Registry) Find(match func(*model.Customer) bool) []*model.Customer {
	var out []*model.Customer
	for _, c := range r.rows {
		if match(c) {
			out = append(out, c)
		}
	}
	return out
}

// Merge fills the empty fields of the kept profile from the duplicate.
func (r *Registry) Merge(keep, dup *model.Customer) {
	if keep.Name == "" {
		keep.Name = dup.Name
	}
	if keep.Phone == "" {
		keep.Phone = dup.Phone
	}
	if keep.Password == "" {
		keep.Password = dup.Password
	}
	keep.Tags = append(keep.Tags, dup.Tags...)
}
