// Package clients declares the downstream services of the product page and their fakes.
package clients

import (
	"context"
	"errors"
	"fmt"
)

// Downstream errors.
var (
	ErrNotFound = errors.New("not found")
	ErrTimeout  = errors.New("timeout")
)

// Info is the catalog answer.
type Info struct {
	Title       string
	Description string
	Internal    string
}

// Offer is one seller offer.
type Offer struct {
	Seller string
	Price  int
	Note   string
}

// Delivery is the delivery estimate.
type Delivery struct {
	Text  string
	Depot string
}

// Catalog gives product data.
type Catalog interface {
	Info(ctx context.Context, sku string) (Info, error)
}

// Offers gives seller offers.
type Offers interface {
	List(ctx context.Context, sku string) ([]Offer, error)
}

// Logistics estimates delivery.
type Logistics interface {
	Estimate(ctx context.Context, sku, city string) (Delivery, error)
}

// FakeCatalog answers with a fixed card.
type FakeCatalog struct{ Card Info }

// Info implements Catalog.
func (f FakeCatalog) Info(context.Context, string) (Info, error) { return f.Card, nil }

// FakeOffers answers with fixed offers.
type FakeOffers struct{ Items []Offer }

// List implements Offers.
func (f FakeOffers) List(context.Context, string) ([]Offer, error) { return f.Items, nil }

// FakeLogistics builds the text from the city.
type FakeLogistics struct{ Depot string }

// Estimate implements Logistics.
func (f FakeLogistics) Estimate(_ context.Context, _ string, city string) (Delivery, error) {
	return Delivery{Text: "to " + city, Depot: f.Depot}, nil
}

// Broken fails every call with its error.
type Broken struct {
	Err  error
	Addr string
}

// Info implements Catalog.
func (b Broken) Info(_ context.Context, sku string) (Info, error) {
	return Info{}, fmt.Errorf("catalog %s sku %s: %w", b.Addr, sku, b.Err)
}

// List implements Offers.
func (b Broken) List(_ context.Context, sku string) ([]Offer, error) {
	return []Offer{{Note: sku}}, fmt.Errorf("offers %s: %w", b.Addr, b.Err)
}

// Estimate implements Logistics.
func (b Broken) Estimate(_ context.Context, _, city string) (Delivery, error) {
	return Delivery{Text: city}, b.Err
}
