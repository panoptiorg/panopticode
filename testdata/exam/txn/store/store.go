// Package store is an in-memory key value store with transactions.
package store

import (
	"context"
	"errors"
	"fmt"
)

type Row struct {
	Owner string
	Memo  string
}

type DB struct {
	rows    map[string]Row
	journal []string
}

func Open() *DB { return &DB{rows: map[string]Row{}} }

func (d *DB) Row(id string) (Row, bool) {
	r, ok := d.rows[id]
	return r, ok
}

func (d *DB) Journal() []string { return d.journal }

type Tx struct {
	db     *DB
	staged map[string]Row
	notes  []string
}

func (t *Tx) Put(id string, r Row) { t.staged[id] = r }

func (t *Tx) Note(s string) { t.notes = append(t.notes, s) }

var ErrConflict = errors.New("conflict")

func (t *Tx) Insert(id string, r Row) error {
	if _, ok := t.db.rows[id]; ok {
		return fmt.Errorf("insert %s (owner %s): %w", id, r.Owner, ErrConflict)
	}
	t.staged[id] = r
	return nil
}

// WithTx applies the staged rows only when f succeeds.
func (d *DB) WithTx(ctx context.Context, f func(tx *Tx) error) error {
	tx := &Tx{db: d, staged: map[string]Row{}}
	if err := f(tx); err != nil {
		return fmt.Errorf("rollback: %w", err)
	}
	for id, r := range tx.staged {
		d.rows[id] = r
	}
	d.journal = append(d.journal, tx.notes...)
	return nil
}

type txKey struct{}

// InTx puts the transaction into the context for code that only gets a ctx.
func (d *DB) InTx(ctx context.Context, f func(ctx context.Context) error) error {
	return d.WithTx(ctx, func(tx *Tx) error {
		return f(context.WithValue(ctx, txKey{}, tx))
	})
}

func From(ctx context.Context) *Tx {
	tx, _ := ctx.Value(txKey{}).(*Tx)
	return tx
}
