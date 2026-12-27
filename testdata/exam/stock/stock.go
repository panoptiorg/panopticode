// Package stock tracks goods in warehouses.
package stock

import (
	"errors"
	"sync"
)

// Item is a stock record.
type Item struct {
	SKU      string
	Cell     string
	Batch    string
	Keeper   string
	Quantity int
}

// Warehouse keeps items by SKU.
type Warehouse struct {
	Code  string
	mu    sync.Mutex
	items map[string]*Item
	log   []string
}

// NewWarehouse builds an empty warehouse.
func NewWarehouse(code string) *Warehouse {
	return &Warehouse{Code: code, items: map[string]*Item{}}
}

// Put adds or replaces an item.
func (w *Warehouse) Put(it Item) {
	w.mu.Lock()
	defer w.mu.Unlock()
	w.items[it.SKU] = &it
}

// Move changes the cell of an item and writes the journal.
func (w *Warehouse) Move(sku, cell string) error {
	w.mu.Lock()
	defer w.mu.Unlock()
	it, ok := w.items[sku]
	if !ok {
		return &MissingError{SKU: sku, Warehouse: w.Code}
	}
	w.log = append(w.log, "from "+it.Cell)
	it.Cell = cell
	return nil
}

// Get returns a copy of the item.
func (w *Warehouse) Get(sku string) (Item, bool) {
	w.mu.Lock()
	defer w.mu.Unlock()
	it, ok := w.items[sku]
	if !ok {
		return Item{}, false
	}
	return *it, true
}

// Journal returns the movement journal.
func (w *Warehouse) Journal() []string { return w.log }

// ErrMissing is the class of MissingError.
var ErrMissing = errors.New("no such item")

// MissingError names the absent item.
type MissingError struct {
	SKU       string
	Warehouse string
}

func (e *MissingError) Error() string { return "no " + e.SKU + " in " + e.Warehouse }

// Is makes the error match ErrMissing.
func (e *MissingError) Is(target error) bool { return target == ErrMissing }
