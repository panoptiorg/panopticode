// Package page merges the downstream answers into one product page.
package page

import (
	"context"
	"errors"
	"slices"
	"sync"

	"example.com/exam/facade/clients"
)

// Code is the answer code of the facade.
type Code int

// Answer codes.
const (
	OK Code = iota
	NotFound
	Unavailable
	Internal
)

// Request asks for a page.
type Request struct {
	SKU     string
	City    string
	Session string
}

// Page is the merged answer.
type Page struct {
	Title    string
	About    string
	Best     clients.Offer
	Delivery string
	Code     Code
	Reason   string
	Warnings []string
}

// Facade calls the services.
type Facade struct {
	catalog   clients.Catalog
	offers    clients.Offers
	logistics clients.Logistics

	mu    sync.Mutex
	cache map[string]Page

	defaultDelivery string
}

// New wires the facade.
func New(c clients.Catalog, o clients.Offers, l clients.Logistics) *Facade {
	return &Facade{catalog: c, offers: o, logistics: l, cache: map[string]Page{}, defaultDelivery: "soon"}
}

// SetDefaultDelivery changes the text used when logistics fails.
func (f *Facade) SetDefaultDelivery(text string) { f.defaultDelivery = text }

// SetOffers swaps the offers client.
func (f *Facade) SetOffers(o clients.Offers) { f.offers = o }

func codeOf(err error) Code {
	switch {
	case err == nil:
		return OK
	case errors.Is(err, clients.ErrNotFound):
		return NotFound
	case errors.Is(err, clients.ErrTimeout):
		return Unavailable
	}
	return Internal
}

// Build merges the three answers. Only a catalog failure fails the page.
func (f *Facade) Build(ctx context.Context, req Request) Page {
	f.mu.Lock()
	defer f.mu.Unlock()
	if p, ok := f.cache[req.SKU]; ok {
		return p
	}
	info, err := f.catalog.Info(ctx, req.SKU)
	if err != nil {
		return Page{Code: codeOf(err), Reason: err.Error()}
	}
	p := Page{Title: info.Title, About: info.Description}
	offers, err := f.offers.List(ctx, req.SKU)
	if err != nil {
		p.Warnings = append(p.Warnings, err.Error())
	} else if len(offers) > 0 {
		p.Best = slices.MinFunc(offers, func(a, b clients.Offer) int { return a.Price - b.Price })
	}
	d, err := f.logistics.Estimate(ctx, req.SKU, req.City)
	if err != nil {
		p.Delivery = f.defaultDelivery
	} else {
		p.Delivery = d.Text
	}
	f.cache[req.SKU] = p
	return p
}

// Forget drops a cached page.
func (f *Facade) Forget(sku string) { delete(f.cache, sku) }
