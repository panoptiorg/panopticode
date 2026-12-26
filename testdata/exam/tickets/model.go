package tickets

import (
	"errors"
	"fmt"
	"strings"
)

type Priority int

const (
	Low Priority = iota
	High
)

func (p Priority) String() string {
	switch p {
	case Low:
		return "low"
	case High:
		return "high"
	}
	return "unknown"
}

type Meta struct {
	Author string
	Tags   []string
}

func (m *Meta) Tag(t string) { m.Tags = append(m.Tags, t) }

type Comment struct {
	By, Text string
	Internal bool
}

type Ticket struct {
	Meta
	ID       int
	Subject  string
	Body     string
	Assignee string
	Priority Priority
	Comments []Comment
	state    State
}

type State interface {
	Label() string
	Next(t *Ticket, actor string) (State, error)
}

var ErrClosed = errors.New("ticket is closed")

type open struct{}

func (open) Label() string { return "open" }

func (open) Next(t *Ticket, actor string) (State, error) {
	t.Assignee = actor
	return working{since: "intake by " + actor}, nil
}

type working struct{ since string }

func (working) Label() string { return "working" }

func (w working) Next(t *Ticket, actor string) (State, error) {
	t.Comments = append(t.Comments, Comment{By: actor, Text: w.since, Internal: true})
	return &closed{resolver: actor}, nil
}

type closed struct{ resolver string }

func (*closed) Label() string { return "closed" }

func (c *closed) Next(*Ticket, string) (State, error) {
	return c, fmt.Errorf("resolved by %s: %w", c.resolver, ErrClosed)
}

func (t *Ticket) Advance(actor string) error {
	if t.state == nil {
		t.state = open{}
	}
	next, err := t.state.Next(t, actor)
	t.state = next
	return err
}

// Public renders the part of a ticket that the customer can see.
func (t *Ticket) Public() string {
	var b strings.Builder
	fmt.Fprintf(&b, "#%d %s [%v]", t.ID, t.Subject, t.Priority)
	for _, c := range t.Comments {
		if c.Internal {
			continue
		}
		fmt.Fprintf(&b, "\n%s: %s", c.By, c.Text)
	}
	return b.String()
}
