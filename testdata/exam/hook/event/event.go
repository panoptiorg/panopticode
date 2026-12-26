// Package event has the webhook payloads and their dispatcher.
package event

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
)

type Envelope struct {
	Type      string          `json:"type"`
	ID        string          `json:"id"`
	Signature string          `json:"signature"`
	Data      json.RawMessage `json:"data"`
}

type Paid struct {
	Order string `json:"order"`
	Payer string `json:"payer"`
}

type Refunded struct {
	Order  string `json:"order"`
	Reason string `json:"reason"`
}

type Handler func(ctx context.Context, e Envelope) (string, error)

var ErrUnknown = errors.New("unknown event type")

type Bus struct {
	handlers map[string]Handler
}

func NewBus() *Bus { return &Bus{handlers: map[string]Handler{}} }

func (b *Bus) On(kind string, h Handler) { b.handlers[kind] = h }

func (b *Bus) Dispatch(ctx context.Context, e Envelope) (string, error) {
	h, ok := b.handlers[e.Type]
	if !ok {
		return "", fmt.Errorf("event %s: %w", e.ID, ErrUnknown)
	}
	return h(ctx, e)
}

// Typed adapts a handler of a concrete payload to a Handler.
func Typed[T any](fn func(ctx context.Context, v T) (string, error)) Handler {
	return func(ctx context.Context, e Envelope) (string, error) {
		var v T
		if err := json.Unmarshal(e.Data, &v); err != nil {
			return "", fmt.Errorf("event %s payload: %w", e.ID, err)
		}
		return fn(ctx, v)
	}
}
