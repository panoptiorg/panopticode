// Package store keeps carts in memory.
package store

import "sync"

// Line is one position of a cart.
type Line struct {
	SKU   string
	Qty   int
	Note  string
	Offer Offer
}

// Offer is the seller offer chosen for a line.
type Offer struct {
	SellerID string
	Promo    string
}

// Cart is the basket of a user.
type Cart struct {
	UserID string
	Lines  []Line
	Promo  string
}

// Add appends a line.
func (c *Cart) Add(l Line) {
	c.Lines = append(c.Lines, l)
}

// Remove drops all lines of the SKU.
func (c *Cart) Remove(sku string) {
	kept := c.Lines[:0]
	for _, l := range c.Lines {
		if l.SKU != sku {
			kept = append(kept, l)
		}
	}
	c.Lines = kept
}

// Repo saves carts by user.
type Repo struct {
	mu    sync.RWMutex
	carts map[string]*Cart
}

// NewRepo builds an empty repository.
func NewRepo() *Repo {
	return &Repo{carts: make(map[string]*Cart)}
}

// Load returns the cart of the user, creating it on first use.
func (r *Repo) Load(user string) *Cart {
	r.mu.Lock()
	defer r.mu.Unlock()
	c, ok := r.carts[user]
	if !ok {
		c = &Cart{UserID: user}
		r.carts[user] = c
	}
	return c
}

// Snapshot returns a copy of the cart value.
func (r *Repo) Snapshot(user string) Cart {
	c := r.Load(user)
	r.mu.RLock()
	defer r.mu.RUnlock()
	out := *c
	out.Lines = append([]Line(nil), c.Lines...)
	return out
}
