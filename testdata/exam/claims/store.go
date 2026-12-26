package claims

import (
	"errors"
	"sync"

	"example.com/exam/claims/flow"
)

var errNoClaim = errors.New("no such claim")

type Store interface {
	Save(c flow.Claim)
	Get(id string) (flow.Claim, error)
}

type memStore struct {
	mu   sync.Mutex
	rows map[string]flow.Claim
}

func newStore() *memStore { return &memStore{rows: map[string]flow.Claim{}} }

func (s *memStore) Save(c flow.Claim) {
	s.mu.Lock()
	defer s.mu.Unlock()
	s.rows[c.ID] = c
}

func (s *memStore) Get(id string) (flow.Claim, error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	c, ok := s.rows[id]
	if !ok {
		return flow.Claim{}, errNoClaim
	}
	return c, nil
}
