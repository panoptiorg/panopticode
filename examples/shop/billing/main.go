// Command billing takes payments for orders.
package main

import (
	"log"
	"net"
	"os"

	"go.uber.org/zap"
	"google.golang.org/grpc"

	billingv1 "example.com/shop/api/billing/v1"
)

func main() {
	logger, err := zap.NewProduction()
	if err != nil {
		log.Fatalf("start logger: %v", err)
	}
	defer func() { _ = logger.Sync() }()

	listener, err := net.Listen("tcp", address())
	if err != nil {
		logger.Fatal("listen", zap.Error(err))
	}
	server := grpc.NewServer()
	billingv1.RegisterBillingServiceServer(server, NewServer(logger, NewLedger()))
	if err := server.Serve(listener); err != nil {
		logger.Fatal("serve", zap.Error(err))
	}
}

func address() string {
	if addr := os.Getenv("BILLING_ADDR"); addr != "" {
		return addr
	}
	return ":9002"
}
