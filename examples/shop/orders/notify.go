package main

import (
	"context"
	"encoding/json"
	"fmt"
	"log/slog"

	"github.com/segmentio/kafka-go"
)

// Notifier is told about each new order.
type Notifier interface {
	OrderCreated(ctx context.Context, order *Order) error
}

// LogNotifier writes new orders to the log.
type LogNotifier struct {
	logger *slog.Logger
}

// OrderCreated implements Notifier.
func (n *LogNotifier) OrderCreated(ctx context.Context, order *Order) error {
	n.logger.InfoContext(ctx, "order created", "order_id", order.ID, "zip", order.ShipTo.Zip)
	return nil
}

type messageWriter interface {
	WriteMessages(ctx context.Context, messages ...kafka.Message) error
}

// QueueNotifier sends new orders to the queue that the mailer reads.
type QueueNotifier struct {
	writer messageWriter
}

type orderEvent struct {
	OrderID string `json:"order_id"`
	Email   string `json:"email"`
	City    string `json:"city"`
}

// OrderCreated implements Notifier.
func (n *QueueNotifier) OrderCreated(ctx context.Context, order *Order) error {
	payload, err := json.Marshal(orderEvent{OrderID: order.ID, Email: order.Email, City: order.ShipTo.City})
	if err != nil {
		return fmt.Errorf("encode order event: %w", err)
	}
	return n.writer.WriteMessages(ctx, kafka.Message{Key: []byte(order.ID), Value: payload})
}
