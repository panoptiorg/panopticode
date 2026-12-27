// Package repo stores product cards.
package repo

import (
	"errors"
	"fmt"
)

// ErrNotFound is returned when a card is absent.
var ErrNotFound = errors.New("product not found")

// Product is a catalog card.
type Product struct {
	SKU      string
	Title    string
	Brand    string
	SellerID string
	Tags     []string
	Attrs    map[string]string
}

// Memory keeps cards in a map.
type Memory struct {
	items map[string]Product
}

// NewMemory builds an empty store.
func NewMemory() *Memory {
	return &Memory{items: map[string]Product{}}
}

// Save puts a card by its SKU.
func (m *Memory) Save(p Product) {
	m.items[p.SKU] = p
}

// Get reads a card.
func (m *Memory) Get(sku string) (Product, error) {
	p, ok := m.items[sku]
	if !ok {
		return Product{}, fmt.Errorf("get %s: %w", sku, ErrNotFound)
	}
	return p, nil
}
