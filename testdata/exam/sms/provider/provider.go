// Package provider holds the SMS vendors.
package provider

import (
	"errors"
	"fmt"
)

type Message struct {
	Phone string
	Text  string
	Tag   string
}

type Receipt struct {
	Vendor string
	ID     string
	Echo   string
}

type Sender interface {
	Send(m Message) (Receipt, error)
}

var ErrUnavailable = errors.New("vendor unavailable")

// Down is a vendor that always fails and tells what it could not deliver.
type Down struct{ Vendor string }

func (d Down) Send(m Message) (Receipt, error) {
	return Receipt{Vendor: d.Vendor}, fmt.Errorf("%s: no route to %s: %w", d.Vendor, m.Phone, ErrUnavailable)
}

// Echo is a vendor that returns the text it accepted.
type Echo struct {
	Vendor string
	Prefix string
}

func (e *Echo) Send(m Message) (Receipt, error) {
	return Receipt{Vendor: e.Vendor, ID: e.Prefix + "-1", Echo: m.Text}, nil
}

// Flaky fails a fixed number of times and then succeeds.
type Flaky struct {
	Left    int
	Answers []string
}

func (f *Flaky) Send(m Message) (Receipt, error) {
	if f.Left > 0 {
		f.Left--
		ans := f.Answers[0]
		f.Answers = f.Answers[1:]
		return Receipt{}, errors.New(ans)
	}
	return Receipt{Vendor: "flaky", ID: f.Answers[0]}, nil
}
