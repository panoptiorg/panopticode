// Package domain holds the order aggregate and its status machine.
package domain

import (
	"errors"
	"fmt"
)

type Status string

const (
	StatusNew       Status = "new"
	StatusPaid      Status = "paid"
	StatusShipped   Status = "shipped"
	StatusCancelled Status = "cancelled"
)

var (
	ErrNotFound     = errors.New("order not found")
	ErrEmptyAddress = errors.New("address is empty")
)

type Item struct {
	SKU string
	Qty int
}

type Contact struct {
	Name  string
	Phone string
}

type Order struct {
	ID         string
	CustomerID string
	Contact    Contact
	Address    string
	Comment    string
	Status     Status
	Items      []Item
	History    []string
}

type TransitionError struct {
	OrderID string
	From    Status
	To      Status
}

func (e *TransitionError) Error() string {
	return fmt.Sprintf("order %s: cannot move from %s to %s", e.OrderID, e.From, e.To)
}

var allowed = map[Status][]Status{
	StatusNew:  {StatusPaid, StatusCancelled},
	StatusPaid: {StatusShipped, StatusCancelled},
}

func (o *Order) MoveTo(next Status) error {
	for _, s := range allowed[o.Status] {
		if s == next {
			o.History = append(o.History, string(o.Status))
			o.Status = next
			return nil
		}
	}
	return &TransitionError{OrderID: o.ID, From: o.Status, To: next}
}

func (o *Order) Validate() error {
	if o.Address == "" {
		return fmt.Errorf("validate order %s: %w", o.ID, ErrEmptyAddress)
	}
	return nil
}
