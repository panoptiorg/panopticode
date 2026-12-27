// Package token holds the in-memory token and session types.
package token

import (
	"errors"
	"strings"
)

type Claims struct {
	Subject string
	Email   string
	Roles   []string
}

type Token struct {
	Secret string
	Claims Claims
}

// String never exposes the secret.
func (t Token) String() string { return "token(" + t.Claims.Subject + ")" }

var ErrMalformed = errors.New("malformed authorization header")

// Bearer returns the credential of an Authorization header.
func Bearer(header string) (string, error) {
	rest, ok := strings.CutPrefix(header, "Bearer ")
	if !ok {
		return "", ErrMalformed
	}
	return strings.TrimSpace(rest), nil
}

type Store struct {
	byID   map[string]Token
	nextID int
}

func NewStore() *Store { return &Store{byID: map[string]Token{}} }

func (s *Store) Put(id string, t Token) { s.byID[id] = t }

func (s *Store) Get(id string) (Token, bool) {
	t, ok := s.byID[id]
	return t, ok
}

func (s *Store) Revoke(id string) { delete(s.byID, id) }

func (s *Store) Len() int { return len(s.byID) }
