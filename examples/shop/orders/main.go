// Command orders accepts and lists the orders of the shop.
package main

import (
	"database/sql"
	"fmt"
	"log/slog"
	"net"
	"os"

	_ "github.com/jackc/pgx/v5/stdlib"
	"github.com/segmentio/kafka-go"
	"google.golang.org/grpc"
	"google.golang.org/grpc/credentials/insecure"

	billingv1 "example.com/shop/api/billing/v1"
	ordersv1 "example.com/shop/api/orders/v1"
)

func main() {
	logger := slog.New(slog.NewJSONHandler(os.Stdout, nil))
	if err := run(logger); err != nil {
		logger.Error("orders stopped", "error", err)
		os.Exit(1)
	}
}

func run(logger *slog.Logger) error {
	db, err := sql.Open("pgx", os.Getenv("DATABASE_URL"))
	if err != nil {
		return fmt.Errorf("open database: %w", err)
	}
	defer db.Close()

	conn, err := grpc.NewClient(os.Getenv("BILLING_ADDR"), grpc.WithTransportCredentials(insecure.NewCredentials()))
	if err != nil {
		return fmt.Errorf("connect to billing: %w", err)
	}
	defer conn.Close()

	writer := &kafka.Writer{Addr: kafka.TCP(os.Getenv("KAFKA_ADDR")), Topic: "order-events"}
	defer writer.Close()

	listener, err := net.Listen("tcp", ":9001")
	if err != nil {
		return fmt.Errorf("listen: %w", err)
	}
	notifiers := []Notifier{&LogNotifier{logger: logger}, &QueueNotifier{writer: writer}}
	server := grpc.NewServer()
	ordersv1.RegisterOrdersServiceServer(server,
		NewServer(logger, NewStore(db), billingv1.NewBillingServiceClient(conn), notifiers))
	return server.Serve(listener)
}
