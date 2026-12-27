package main

import (
	"context"
	"database/sql"
	"fmt"

	ordersv1 "example.com/shop/api/orders/v1"
)

// Store keeps the orders in the database.
type Store struct {
	db *sql.DB
}

// NewStore returns a store on top of an open database.
func NewStore(db *sql.DB) *Store {
	return &Store{db: db}
}

// Insert saves a new order.
func (s *Store) Insert(ctx context.Context, o *Order) error {
	_, err := s.db.ExecContext(ctx,
		"INSERT INTO orders (id, email, street, city, total_cents, status) VALUES ($1, $2, $3, $4, $5, 'new')",
		o.ID, o.Email, o.ShipTo.Street, o.ShipTo.City, o.TotalCents)
	if err != nil {
		return fmt.Errorf("insert order: %w", err)
	}
	return nil
}

// Get reads one order.
func (s *Store) Get(ctx context.Context, id string) (*ordersv1.Order, error) {
	order := &ordersv1.Order{}
	row := s.db.QueryRowContext(ctx, "SELECT id, status, total_cents FROM orders WHERE id = $1", id)
	if err := row.Scan(&order.Id, &order.Status, &order.TotalCents); err != nil {
		return nil, fmt.Errorf("read order: %w", err)
	}
	return order, nil
}

// List reads one page of the orders with a status. An empty sortBy sorts by id.
func (s *Store) List(ctx context.Context, status, sortBy string, limit, offset int32) ([]*ordersv1.Order, error) {
	if sortBy == "" {
		sortBy = "id"
	}
	// A column name cannot be a placeholder.
	query := "SELECT id, status, total_cents FROM orders WHERE status = $1 ORDER BY " + sortBy + " LIMIT $2 OFFSET $3"
	rows, err := s.db.QueryContext(ctx, query, status, limit, offset)
	if err != nil {
		return nil, fmt.Errorf("list orders: %w", err)
	}
	defer rows.Close()

	var orders []*ordersv1.Order
	for rows.Next() {
		order := &ordersv1.Order{}
		if err := rows.Scan(&order.Id, &order.Status, &order.TotalCents); err != nil {
			return nil, fmt.Errorf("scan order: %w", err)
		}
		orders = append(orders, order)
	}
	return orders, rows.Err()
}
