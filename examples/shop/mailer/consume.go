package main

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"log/slog"

	"github.com/segmentio/kafka-go"
)

type messageReader interface {
	ReadMessage(ctx context.Context) (kafka.Message, error)
}

type orderEvent struct {
	OrderID string `json:"order_id"`
	Email   string `json:"email"`
	City    string `json:"city"`
}

// consume handles messages until the context ends.
func consume(ctx context.Context, logger *slog.Logger, reader messageReader, sender *Sender) error {
	for {
		message, err := reader.ReadMessage(ctx)
		if errors.Is(err, context.Canceled) {
			return nil
		}
		if err != nil {
			return fmt.Errorf("read message: %w", err)
		}
		if err := handle(ctx, logger, message, sender); err != nil {
			logger.ErrorContext(ctx, "confirmation not sent", "offset", message.Offset, "error", err)
		}
	}
}

func handle(ctx context.Context, logger *slog.Logger, message kafka.Message, sender *Sender) error {
	var event orderEvent
	if err := json.Unmarshal(message.Value, &event); err != nil {
		return fmt.Errorf("decode order event: %w", err)
	}
	logger.InfoContext(ctx, "send confirmation", "order_id", event.OrderID, "email", event.Email)
	return sender.Send(ctx, event)
}
