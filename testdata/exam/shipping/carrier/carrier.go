// Package carrier holds the delivery service clients.
package carrier

import (
	"errors"
	"fmt"
	"strings"
)

type Parcel struct {
	ID        string
	Recipient string
	Street    string
	Door      string
}

type Booking struct {
	Tracking string
	Label    string
}

type Client interface {
	Book(p Parcel) (Booking, error)
}

// Courier prints the whole address on the label.
type Courier struct{ Depot string }

func (c Courier) Book(p Parcel) (Booking, error) {
	return Booking{
		Tracking: "cr-" + p.ID,
		Label:    strings.Join([]string{c.Depot, p.Recipient, p.Street, p.Door}, ", "),
	}, nil
}

// Locker needs no recipient and no address.
type Locker struct{ Station string }

func (l Locker) Book(p Parcel) (Booking, error) {
	return Booking{Tracking: "lk-" + p.ID, Label: "station " + l.Station}, nil
}

var ErrUnavailable = errors.New("carrier unavailable")

// Down is a carrier that refuses every parcel.
type Down struct{}

func (Down) Book(p Parcel) (Booking, error) {
	return Booking{}, fmt.Errorf("book parcel for %s: %w", p.Recipient, ErrUnavailable)
}

// Logged wraps a client and reports every call to the hook.
type Logged struct {
	Client
	Before func(Parcel)
}

func (l Logged) Book(p Parcel) (Booking, error) {
	l.Before(p)
	return l.Client.Book(p)
}
