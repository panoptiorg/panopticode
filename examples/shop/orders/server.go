package main

import (
	"context"
	"log/slog"

	"github.com/google/uuid"
	"google.golang.org/grpc/codes"
	"google.golang.org/grpc/status"

	billingv1 "example.com/shop/api/billing/v1"
	ordersv1 "example.com/shop/api/orders/v1"
)

const (
	defaultPageSize = 20
	maxPageSize     = 100
)

// Server implements the orders API.
type Server struct {
	ordersv1.UnimplementedOrdersServiceServer

	logger    *slog.Logger
	store     *Store
	billing   billingv1.BillingServiceClient
	notifiers []Notifier
	planners  map[string]func(context.Context, *Order)
}

// NewServer wires the orders API to its dependencies.
func NewServer(logger *slog.Logger, store *Store, billing billingv1.BillingServiceClient, notifiers []Notifier) *Server {
	s := &Server{logger: logger, store: store, billing: billing, notifiers: notifiers}
	s.planners = map[string]func(context.Context, *Order){
		"courier": s.planCourier,
		"pickup":  s.planPickup,
	}
	return s
}

// CreateOrder saves an order, takes the payment and tells the notifiers.
func (s *Server) CreateOrder(ctx context.Context, req *ordersv1.CreateOrderRequest) (*ordersv1.CreateOrderResponse, error) {
	order, err := newOrder(req)
	if err != nil {
		return nil, status.Error(codes.InvalidArgument, err.Error())
	}
	s.logger.InfoContext(ctx, "shipping zone", "country", fieldText(req.GetAddress(), "Country"))
	s.recordReceived(ctx, order)

	if err := s.store.Insert(ctx, order); err != nil {
		s.logger.ErrorContext(ctx, "save order", "order_id", order.ID, "error", err)
		return nil, status.Error(codes.Internal, "the order was not saved")
	}
	receipt, err := s.charge(ctx, order)
	if err != nil {
		s.logger.ErrorContext(ctx, "charge failed", "order_id", order.ID, "error", err)
		return nil, status.Error(codes.Internal, "the payment failed")
	}
	s.planners[order.Method](ctx, order)
	for _, notifier := range s.notifiers {
		if err := notifier.OrderCreated(ctx, order); err != nil {
			s.logger.WarnContext(ctx, "notify", "order_id", order.ID, "error", err)
		}
	}
	return &ordersv1.CreateOrderResponse{OrderId: order.ID, Receipt: receipt}, nil
}

type orderSummary struct {
	City    string
	Contact string
}

func (s *Server) recordReceived(ctx context.Context, order *Order) {
	summary := orderSummary{City: order.ShipTo.City, Contact: order.Email}
	// The log must show that there is a contact, not who it is.
	summary.Contact = "(hidden)"
	s.logSummary(ctx, summary)
}

func (s *Server) logSummary(ctx context.Context, summary orderSummary) {
	s.logger.InfoContext(ctx, "order received", "city", summary.City, "contact", summary.Contact)
}

func (s *Server) charge(ctx context.Context, order *Order) (string, error) {
	response, err := s.billing.Charge(ctx, &billingv1.ChargeRequest{
		OrderId:       order.ID,
		AmountCents:   order.TotalCents,
		CustomerEmail: order.Email,
		Comment:       order.Note,
	})
	if err != nil {
		return "", err
	}
	s.logger.InfoContext(ctx, "charged", "order_id", order.ID, "answer", response.GetMessage())
	return response.GetMessage(), nil
}

func (s *Server) planCourier(ctx context.Context, order *Order) {
	s.logger.InfoContext(ctx, "courier booked", "order_id", order.ID, "instructions", order.Instructions)
}

func (s *Server) planPickup(ctx context.Context, order *Order) {
	s.logger.InfoContext(ctx, "pickup booked", "order_id", order.ID, "point", order.PickupPoint)
}

// GetOrder returns one order with its receipt.
func (s *Server) GetOrder(ctx context.Context, req *ordersv1.GetOrderRequest) (*ordersv1.Order, error) {
	if _, err := uuid.Parse(req.GetId()); err != nil {
		return nil, status.Error(codes.InvalidArgument, "the id is not a UUID")
	}
	s.logger.InfoContext(ctx, "read order", "order_id", req.GetId())

	order, err := s.store.Get(ctx, req.GetId())
	if err != nil {
		s.logger.ErrorContext(ctx, "read order", "error", err)
		return nil, status.Error(codes.NotFound, "no such order")
	}
	receipt, err := s.billing.Receipt(ctx, &billingv1.ReceiptRequest{OrderId: req.GetId()})
	if err != nil {
		s.logger.WarnContext(ctx, "no receipt", "error", err)
		return order, nil
	}
	order.Receipt = receipt.GetText()
	return order, nil
}

// ListOrders returns one page of the orders with a status.
func (s *Server) ListOrders(ctx context.Context, req *ordersv1.ListOrdersRequest) (*ordersv1.ListOrdersResponse, error) {
	var filter string
	switch req.GetStatus() {
	case "new", "paid", "shipped":
		filter = req.GetStatus()
	default:
		return nil, status.Error(codes.InvalidArgument, "unknown status")
	}
	s.logger.InfoContext(ctx, "list orders", "status", filter)

	page := req.GetPage()
	size := page.GetSize()
	if size <= 0 || size > maxPageSize {
		size = defaultPageSize
	}
	offset := max(page.GetNumber()-1, 0) * size
	orders, err := s.store.List(ctx, filter, page.GetSortBy(), size, offset)
	if err != nil {
		s.logger.ErrorContext(ctx, "list orders", "error", err)
		return nil, status.Error(codes.Internal, "the list is not available")
	}
	return &ordersv1.ListOrdersResponse{Orders: orders}, nil
}
