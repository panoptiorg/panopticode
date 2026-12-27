// Command mailer sends a confirmation for each new order.
package main

import (
	"context"
	"log/slog"
	"net/http"
	"os"
	"os/signal"
	"strings"
	"time"

	"github.com/segmentio/kafka-go"
)

func main() {
	logger := slog.New(slog.NewJSONHandler(os.Stdout, nil))
	ctx, stop := signal.NotifyContext(context.Background(), os.Interrupt)
	defer stop()

	reader := kafka.NewReader(kafka.ReaderConfig{
		Brokers: strings.Split(os.Getenv("KAFKA_ADDR"), ","),
		GroupID: "mailer",
		Topic:   "order-events",
	})
	defer reader.Close()

	sender := &Sender{client: &http.Client{Timeout: 10 * time.Second}, url: os.Getenv("MAIL_URL")}
	if err := consume(ctx, logger, reader, sender); err != nil {
		logger.Error("mailer stopped", "error", err)
		os.Exit(1)
	}
}
