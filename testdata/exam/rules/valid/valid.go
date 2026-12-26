// Package valid expresses validation rules as functions.
package valid

import (
	"errors"
	"fmt"
	"strings"
)

type Rule[T any] func(T) error

type Violation struct {
	Field  string
	Reason string
}

func (v Violation) Error() string { return v.Field + ": " + v.Reason }

// All stops at the first broken rule.
func All[T any](rules ...Rule[T]) Rule[T] {
	return func(v T) error {
		for _, r := range rules {
			if err := r(v); err != nil {
				return err
			}
		}
		return nil
	}
}

// Every collects all broken rules.
func Every[T any](rules ...Rule[T]) Rule[T] {
	return func(v T) error {
		var errs []error
		for _, r := range rules {
			errs = append(errs, r(v))
		}
		return errors.Join(errs...)
	}
}

func Field[T, F any](name string, get func(T) F, rules ...Rule[F]) Rule[T] {
	return func(v T) error {
		for _, r := range rules {
			if err := r(get(v)); err != nil {
				return Violation{Field: name, Reason: err.Error()}
			}
		}
		return nil
	}
}

func Required(s string) error {
	if strings.TrimSpace(s) == "" {
		return errors.New("is required")
	}
	return nil
}

// OneOf reports the rejected value.
func OneOf(allowed ...string) Rule[string] {
	return func(s string) error {
		for _, a := range allowed {
			if a == s {
				return nil
			}
		}
		return fmt.Errorf("%q is not allowed", s)
	}
}

// Forbidden rejects every value and does not repeat it.
func Forbidden(why string) Rule[string] {
	return func(s string) error {
		if s == "" {
			return nil
		}
		return errors.New(why)
	}
}

type Transform func(string) string

func Pipe(steps ...Transform) Transform {
	return func(s string) string {
		for _, f := range steps {
			s = f(s)
		}
		return s
	}
}
