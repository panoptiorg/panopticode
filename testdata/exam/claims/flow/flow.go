// Package flow keeps the approval chain of a claim.
package flow

import (
	"errors"
	"fmt"
)

type Role string

const (
	Clerk    Role = "clerk"
	Lead     Role = "lead"
	Director Role = "director"
)

type Decision struct {
	By      string
	Role    Role
	Comment string
}

type Claim struct {
	ID        string
	Title     string
	Applicant string
	Amount    int
	Status    string
	History   []Decision
}

var ErrWrongRole = errors.New("wrong role for this step")

type Step struct {
	Need Role
	Next string
}

type Chain map[string]Step

func Standard() Chain {
	return Chain{
		"new":     {Need: Clerk, Next: "checked"},
		"checked": {Need: Lead, Next: "approved"},
	}
}

func (c Chain) Apply(cl *Claim, d Decision) error {
	step, ok := c[cl.Status]
	if !ok || step.Need != d.Role {
		return fmt.Errorf("claim %s in %s by %s: %w", cl.ID, cl.Status, d.By, ErrWrongRole)
	}
	cl.History = append(cl.History, d)
	cl.Status = step.Next
	return nil
}
