package catalog

import (
	"errors"

	"example.com/exam/catalog/repo"
)

// Store is what the service needs from a repository.
type Store interface {
	Save(p repo.Product)
	Get(sku string) (repo.Product, error)
}

// Card is the public view of a product.
type Card struct {
	SKU   string
	Title string
	Brand string
}

// Service serves product cards.
type Service struct {
	store    Store
	fallback Card
}

// Option configures the service.
type Option func(*Service)

// WithFallback sets the card shown when the store fails.
func WithFallback(c Card) Option {
	return func(s *Service) { s.fallback = c }
}

// NewService builds the service.
func NewService(store Store, opts ...Option) *Service {
	s := &Service{store: store, fallback: Card{Title: "unavailable"}}
	for _, o := range opts {
		o(s)
	}
	return s
}

// Card returns the view of the SKU, or the fallback.
func (s *Service) Card(sku string) (Card, string) {
	p, err := s.store.Get(sku)
	switch {
	case errors.Is(err, repo.ErrNotFound):
		return s.fallback, "NOT_FOUND"
	case err != nil:
		return s.fallback, "INTERNAL"
	}
	return Card{SKU: p.SKU, Title: p.Title, Brand: p.Brand}, "OK"
}
