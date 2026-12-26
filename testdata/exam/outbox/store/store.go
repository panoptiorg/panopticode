// Package store keeps the outbox table.
package store

import (
	"fmt"
	"sync"
)

type Status string

const (
	Pending Status = "pending"
	Sent    Status = "sent"
	Failed  Status = "failed"
)

type Record struct {
	ID        int
	Topic     string
	Recipient string
	Body      string
	Status    Status
	LastError string
}

type Table struct {
	mu   sync.Mutex
	rows []Record
}

func (t *Table) Insert(r Record) int {
	t.mu.Lock()
	defer t.mu.Unlock()
	r.ID = len(t.rows) + 1
	r.Status = Pending
	t.rows = append(t.rows, r)
	return r.ID
}

func (t *Table) Pending(topic string) []Record {
	t.mu.Lock()
	defer t.mu.Unlock()
	var out []Record
	for _, r := range t.rows {
		if r.Status == Pending && r.Topic == topic {
			out = append(out, r)
		}
	}
	return out
}

func (t *Table) MarkSent(id int) {
	t.mu.Lock()
	defer t.mu.Unlock()
	t.rows[id-1].Status = Sent
}

func (t *Table) MarkFailed(id int, err error) {
	t.mu.Lock()
	defer t.mu.Unlock()
	t.rows[id-1].Status = Failed
	t.rows[id-1].LastError = err.Error()
}

func (t *Table) Get(id int) (Record, error) {
	t.mu.Lock()
	defer t.mu.Unlock()
	if id < 1 || id > len(t.rows) {
		return Record{}, fmt.Errorf("record %d: not found", id)
	}
	return t.rows[id-1], nil
}
