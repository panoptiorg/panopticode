package main

import (
	"errors"

	"github.com/google/uuid"

	ordersv1 "example.com/shop/api/orders/v1"
)

// Order is one order of a customer.
type Order struct {
	ID           string
	Email        string
	Note         string
	TotalCents   int64
	ShipTo       Destination
	Method       string
	Instructions string
	PickupPoint  string
}

// Destination is the place where an order goes.
type Destination struct {
	Street  string
	City    string
	Zip     string
	Country string
}

func newOrder(req *ordersv1.CreateOrderRequest) (*Order, error) {
	if req.GetCustomerEmail() == "" || len(req.GetItems()) == 0 {
		return nil, errors.New("an order needs an email and at least one item")
	}
	address := req.GetAddress()
	order := &Order{
		ID:    uuid.NewString(),
		Email: req.GetCustomerEmail(),
		Note:  req.GetNote(),
		ShipTo: Destination{
			Street:  address.GetStreet(),
			City:    address.GetCity(),
			Zip:     address.GetZip(),
			Country: address.GetCountry(),
		},
	}
	for _, item := range req.GetItems() {
		order.TotalCents += item.GetPriceCents() * int64(item.GetQuantity())
	}
	switch delivery := req.GetDelivery().(type) {
	case *ordersv1.CreateOrderRequest_Courier:
		order.Method = "courier"
		order.Instructions = delivery.Courier.GetInstructions()
	case *ordersv1.CreateOrderRequest_Pickup:
		order.Method = "pickup"
		order.PickupPoint = delivery.Pickup.GetPointId()
	default:
		return nil, errors.New("an order needs a delivery method")
	}
	return order, nil
}
