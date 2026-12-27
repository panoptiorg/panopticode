package main

import (
	"testing"

	ordersv1 "example.com/shop/api/orders/v1"
)

func TestNewOrderCountsTheTotal(t *testing.T) {
	order, err := newOrder(&ordersv1.CreateOrderRequest{
		CustomerEmail: "buyer@example.com",
		Items: []*ordersv1.Item{
			{Sku: "a", Quantity: 2, PriceCents: 100},
			{Sku: "b", Quantity: 1, PriceCents: 50},
		},
		Delivery: &ordersv1.CreateOrderRequest_Pickup{Pickup: &ordersv1.PickupDelivery{PointId: "p1"}},
	})
	if err != nil {
		t.Fatalf("new order: %v", err)
	}
	if order.TotalCents != 250 || order.Method != "pickup" {
		t.Errorf("total = %d, method = %q", order.TotalCents, order.Method)
	}
}
