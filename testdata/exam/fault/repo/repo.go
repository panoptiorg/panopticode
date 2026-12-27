// Package repo is an in-memory store of customers.
package repo

import (
	"errors"
	"fmt"
)

var ErrNoRows = errors.New("no rows")

type Customer struct {
	ID    string
	Email string
	Card  string
}

type QueryError struct {
	Query string
	Arg   string
	Err   error
}

func (q QueryError) Error() string { return fmt.Sprintf("query %s failed: %v", q.Query, q.Err) }
func (q QueryError) Unwrap() error { return q.Err }

type Customers struct {
	rows map[string]Customer
}

func NewCustomers(cs ...Customer) *Customers {
	r := &Customers{rows: map[string]Customer{}}
	for _, c := range cs {
		r.rows[c.ID] = c
	}
	return r
}

func (r *Customers) Get(id string) (Customer, error) {
	c, ok := r.rows[id]
	if !ok {
		return Customer{}, QueryError{Query: "customer_by_id", Arg: id, Err: ErrNoRows}
	}
	return c, nil
}
