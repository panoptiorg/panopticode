// Command gateway is the public HTTP API of the shop.
package main

import (
	"log/slog"
	"net/http"
	"os"
	"time"

	"google.golang.org/grpc"
	"google.golang.org/grpc/credentials/insecure"

	ordersv1 "example.com/shop/api/orders/v1"
)

func main() {
	logger := slog.New(slog.NewJSONHandler(os.Stdout, nil))
	conn, err := grpc.NewClient(os.Getenv("ORDERS_ADDR"), grpc.WithTransportCredentials(insecure.NewCredentials()))
	if err != nil {
		logger.Error("connect to orders", "error", err)
		os.Exit(1)
	}
	defer conn.Close()

	handler := &Handler{logger: logger, orders: ordersv1.NewOrdersServiceClient(conn)}
	server := &http.Server{Addr: ":8080", Handler: handler.Routes(), ReadHeaderTimeout: 5 * time.Second}
	if err := server.ListenAndServe(); err != nil {
		logger.Error("serve", "error", err)
		os.Exit(1)
	}
}
