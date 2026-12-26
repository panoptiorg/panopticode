// Package policy decides who may do what.
package policy

import (
	"errors"
	"fmt"
)

type Role uint8

const (
	Guest Role = iota
	Clerk
	Admin
)

var roleNames = map[Role]string{Guest: "guest", Clerk: "clerk", Admin: "admin"}

func (r Role) String() string { return roleNames[r] }

type Subject struct {
	Login  string
	Email  string
	Role   Role
	Groups []string
}

type Resource struct {
	ID    string
	Owner string
	Title string
}

var ErrForbidden = errors.New("forbidden")

type DenyError struct {
	Who    Subject
	Action string
	Reason string
}

func (d *DenyError) Error() string {
	return fmt.Sprintf("%s may not %s: %s", d.Who.Login, d.Action, d.Reason)
}

func (d *DenyError) Is(target error) bool { return target == ErrForbidden }

type Rule interface {
	Check(s Subject, action string, r *Resource) error
}

type MinRole struct {
	Need Role
	Why  string
}

func (m MinRole) Check(s Subject, action string, _ *Resource) error {
	if s.Role < m.Need {
		return &DenyError{Who: s, Action: action, Reason: m.Why}
	}
	return nil
}

type OwnerOnly struct{}

func (OwnerOnly) Check(s Subject, action string, r *Resource) error {
	if s.Login != r.Owner && s.Role != Admin {
		return fmt.Errorf("resource %s of %s: %w", r.ID, r.Owner, ErrForbidden)
	}
	return nil
}

type All []Rule

func (a All) Check(s Subject, action string, r *Resource) error {
	for _, rule := range a {
		if err := rule.Check(s, action, r); err != nil {
			return err
		}
	}
	return nil
}

type Any []Rule

func (a Any) Check(s Subject, action string, r *Resource) error {
	var errs []error
	for _, rule := range a {
		err := rule.Check(s, action, r)
		if err == nil {
			return nil
		}
		errs = append(errs, err)
	}
	return errors.Join(errs...)
}
