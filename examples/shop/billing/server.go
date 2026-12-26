package main

import (
	"context"
	"fmt"

	"go.uber.org/zap"
	"google.golang.org/grpc/codes"
	"google.golang.org/grpc/status"

	billingv1 "example.com/shop/api/billing/v1"
)

const maxComment = 200

// Server implements the billing API.
type Server struct {
	billingv1.UnimplementedBillingServiceServer

	logger *zap.Logger
	ledger *Ledger
}

// NewServer returns a server that records payments in the ledger.
func NewServer(logger *zap.Logger, ledger *Ledger) *Server {
	return &Server{logger: logger, ledger: ledger}
}

// Charge takes the payment for one order.
func (s *Server) Charge(_ context.Context, req *billingv1.ChargeRequest) (*billingv1.ChargeResponse, error) {
	p := payment{
		OrderID: req.GetOrderId(),
		Cents:   req.GetAmountCents(),
		Email:   req.GetCustomerEmail(),
		Comment: req.GetComment(),
	}
	if len(p.Comment) > maxComment {
		return nil, status.Errorf(codes.InvalidArgument, "comment is too long: %q", p.Comment)
	}
	s.logPayment(p)

	return &billingv1.ChargeResponse{
		ChargeId: s.ledger.Add(p),
		Message:  fmt.Sprintf("charged %d cents, note: %s", p.Cents, p.Comment),
	}, nil
}

func (s *Server) logPayment(p payment) {
	s.logger.Info("charge requested",
		zap.String("order_id", p.OrderID),
		zap.Int64("cents", p.Cents),
		zap.String("customer", p.Email),
		zap.String("comment", p.Comment),
	)
}

// Receipt returns the receipt text of a paid order.
func (s *Server) Receipt(_ context.Context, req *billingv1.ReceiptRequest) (*billingv1.ReceiptResponse, error) {
	p, ok := s.ledger.Find(req.GetOrderId())
	if !ok {
		return nil, status.Errorf(codes.NotFound, "no payment for order %q", req.GetOrderId())
	}
	s.logger.Info("receipt built", zap.String("order_id", req.GetOrderId()))
	return &billingv1.ReceiptResponse{Text: fmt.Sprintf("%d cents (%s)", p.Cents, p.Comment)}, nil
}
