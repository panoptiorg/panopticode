package main

import (
	"strconv"
	"sync"
)

type payment struct {
	OrderID string
	Cents   int64
	Email   string
	Comment string
}

// Ledger keeps the payments in memory.
type Ledger struct {
	mu       sync.Mutex
	payments map[string]payment
}

// NewLedger returns an empty ledger.
func NewLedger() *Ledger {
	return &Ledger{payments: map[string]payment{}}
}

// Add stores a payment and returns its number.
func (l *Ledger) Add(p payment) string {
	l.mu.Lock()
	defer l.mu.Unlock()
	l.payments[p.OrderID] = p
	return "ch-" + strconv.Itoa(len(l.payments))
}

// Find returns the payment of an order.
func (l *Ledger) Find(orderID string) (payment, bool) {
	l.mu.Lock()
	defer l.mu.Unlock()
	p, ok := l.payments[orderID]
	return p, ok
}
