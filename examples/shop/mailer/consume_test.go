package main

import (
	"context"
	"io"
	"log/slog"
	"net/http"
	"strings"
	"testing"

	"github.com/segmentio/kafka-go"
)

type roundTrip func(*http.Request) (*http.Response, error)

func (f roundTrip) RoundTrip(r *http.Request) (*http.Response, error) { return f(r) }

func TestHandleSendsTheMail(t *testing.T) {
	var sent string
	client := &http.Client{Transport: roundTrip(func(r *http.Request) (*http.Response, error) {
		body, err := io.ReadAll(r.Body)
		sent = string(body)
		return &http.Response{StatusCode: http.StatusOK, Body: http.NoBody}, err
	})}
	logger := slog.New(slog.NewTextHandler(io.Discard, nil))
	message := kafka.Message{Value: []byte(`{"order_id":"o1","email":"buyer@example.com","city":"Oslo"}`)}

	err := handle(context.Background(), logger, message, &Sender{client: client, url: "http://mail.example.com"})
	if err != nil {
		t.Fatalf("handle: %v", err)
	}
	if !strings.Contains(sent, "buyer@example.com") {
		t.Errorf("body = %s", sent)
	}
}
