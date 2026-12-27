// Package ticket is the support ticket and its history.
package ticket

import (
	"errors"
	"fmt"
)

type Meta struct {
	Author string
	Source string
}

type Ticket struct {
	Meta
	ID       int
	Title    string
	Body     string
	Assignee *Agent
	Comments []Comment
}

type Agent struct {
	Login string
	Email string
}

type Comment struct {
	By       string
	Text     string
	Internal bool
}

var ErrEmptyComment = errors.New("empty comment")

type ValidationError struct {
	Problems []string
}

func (v *ValidationError) Error() string { return fmt.Sprint(v.Problems) }

func (t *Ticket) Comment(c Comment) error {
	if c.Text == "" {
		return fmt.Errorf("ticket %d, comment by %s: %w", t.ID, c.By, ErrEmptyComment)
	}
	t.Comments = append(t.Comments, c)
	return nil
}

// Visible returns the comments a customer may read.
func (t Ticket) Visible() []string {
	var out []string
	for _, c := range t.Comments {
		if c.Internal {
			continue
		}
		out = append(out, c.Text)
	}
	return out
}

// Require reports each required field that is empty, together with what the
// client did send as title.
func Require(t Ticket) error {
	var problems []string
	if t.Body == "" {
		problems = append(problems, "body is empty in "+t.Title)
	}
	if t.Author == "" {
		problems = append(problems, "author is empty")
	}
	if len(problems) == 0 {
		return nil
	}
	return &ValidationError{Problems: problems}
}
