// Package sellers holds seller profiles and their clients.
package sellers

import (
	"context"
	"errors"
	"fmt"
)

// Profile is what the registry knows about a seller.
type Profile struct {
	ID      string
	Name    string
	INN     string
	Email   string
	Rating  float64
	Address Address
}

// Address is a legal address.
type Address struct {
	City   string
	Street string
}

// Registry finds seller profiles.
type Registry interface {
	Find(ctx context.Context, id string) (Profile, error)
}

// StaticRegistry answers from a map.
type StaticRegistry map[string]Profile

// Find implements Registry.
func (r StaticRegistry) Find(_ context.Context, id string) (Profile, error) {
	p, ok := r[id]
	if !ok {
		return Profile{}, &LookupError{ID: id, Cause: ErrUnknownSeller}
	}
	return p, nil
}

// DownRegistry always fails.
type DownRegistry struct {
	Host string
}

// Find implements Registry.
func (r DownRegistry) Find(context.Context, string) (Profile, error) {
	return Profile{}, fmt.Errorf("dial %s: %w", r.Host, ErrUnavailable)
}

// Errors of the registries.
var (
	ErrUnknownSeller = errors.New("unknown seller")
	ErrUnavailable   = errors.New("registry unavailable")
)

// LookupError tells which seller failed.
type LookupError struct {
	ID    string
	Cause error
}

func (e *LookupError) Error() string { return "seller " + e.ID + ": " + e.Cause.Error() }

// Unwrap gives the cause.
func (e *LookupError) Unwrap() error { return e.Cause }

// Chain asks registries one after another.
type Chain []Registry

// Find implements Registry.
func (c Chain) Find(ctx context.Context, id string) (Profile, error) {
	var last error = ErrUnknownSeller
	for _, r := range c {
		p, err := r.Find(ctx, id)
		if err == nil {
			return p, nil
		}
		last = err
	}
	return Profile{}, last
}
