package auth

import (
	"context"
	"errors"
	"fmt"

	"example.com/exam/auth/token"
)

type principalKey struct{}

type Principal struct {
	UserID string
	Email  string
	Admin  bool
}

func NewContext(ctx context.Context, p *Principal) context.Context {
	return context.WithValue(ctx, principalKey{}, p)
}

func FromContext(ctx context.Context) (*Principal, bool) {
	p, ok := ctx.Value(principalKey{}).(*Principal)
	return p, ok
}

type Authenticator interface {
	Authenticate(ctx context.Context, header string) (*Principal, error)
}

type StoreAuth struct {
	Tokens *token.Store
}

var ErrUnknown = errors.New("unknown token")

func (a StoreAuth) Authenticate(_ context.Context, header string) (*Principal, error) {
	cred, err := token.Bearer(header)
	if err != nil {
		return nil, fmt.Errorf("authenticate %q: %w", header, err)
	}
	t, ok := a.Tokens.Get(cred)
	if !ok {
		return nil, ErrUnknown
	}
	return &Principal{UserID: t.Claims.Subject, Email: t.Claims.Email}, nil
}

type StaticAuth struct{ Service string }

func (s StaticAuth) Authenticate(context.Context, string) (*Principal, error) {
	return &Principal{UserID: s.Service, Admin: true}, nil
}

func MaskEmail(string) string { return "***@***" }
