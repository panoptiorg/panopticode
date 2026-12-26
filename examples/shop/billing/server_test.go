package main

import (
	"context"
	"testing"

	"go.uber.org/zap"

	billingv1 "example.com/shop/api/billing/v1"
)

func TestChargeThenReceipt(t *testing.T) {
	server := NewServer(zap.NewNop(), NewLedger())
	ctx := context.Background()

	if _, err := server.Charge(ctx, &billingv1.ChargeRequest{OrderId: "o1", AmountCents: 250, Comment: "gift"}); err != nil {
		t.Fatalf("charge: %v", err)
	}
	receipt, err := server.Receipt(ctx, &billingv1.ReceiptRequest{OrderId: "o1"})
	if err != nil {
		t.Fatalf("receipt: %v", err)
	}
	if got, want := receipt.GetText(), "250 cents (gift)"; got != want {
		t.Errorf("text = %q, want %q", got, want)
	}
}
