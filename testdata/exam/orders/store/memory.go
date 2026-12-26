// Package store keeps orders in memory.
package store

import (
	"fmt"
	"slices"

	"example.com/exam/orders/domain"
)

type Memory struct {
	byID  map[string]domain.Order
	order []string
}

func NewMemory() *Memory {
	return &Memory{byID: map[string]domain.Order{}}
}

func (m *Memory) Save(o domain.Order) {
	if _, ok := m.byID[o.ID]; !ok {
		m.order = append(m.order, o.ID)
	}
	o.Items = slices.Clone(o.Items)
	m.byID[o.ID] = o
}

func (m *Memory) Get(id string) (domain.Order, error) {
	o, ok := m.byID[id]
	if !ok {
		return domain.Order{}, fmt.Errorf("get order %q: %w", id, domain.ErrNotFound)
	}
	o.Items = slices.Clone(o.Items)
	return o, nil
}

// Page returns the orders of one page, pages count from 1.
func (m *Memory) Page(page, size int) []domain.Order {
	from := (page - 1) * size
	if from >= len(m.order) {
		return nil
	}
	to := min(from+size, len(m.order))
	out := make([]domain.Order, 0, to-from)
	for _, id := range m.order[from:to] {
		out = append(out, m.byID[id])
	}
	return out
}
