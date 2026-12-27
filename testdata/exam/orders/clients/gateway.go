// Package clients talks to the services the order service depends on.
package clients

import "fmt"

type ChargeRequest struct {
	OrderID   string
	CardToken string
	Amount    int
}

type ChargeResult struct {
	Reference string
	Approved  bool
	Reason    string
}

type PaymentGateway interface {
	Charge(req ChargeRequest) (ChargeResult, error)
}

type GatewayError struct {
	Code    string
	OrderID string
}

func (e GatewayError) Error() string {
	return fmt.Sprintf("gateway %s for order %s", e.Code, e.OrderID)
}

// Fake approves every charge below the limit and declines the rest.
type Fake struct {
	Limit int
	Seen  []ChargeRequest
}

func NewFake(limit int) *Fake { return &Fake{Limit: limit} }

func (f *Fake) Charge(req ChargeRequest) (ChargeResult, error) {
	f.Seen = append(f.Seen, req)
	if req.Amount > f.Limit {
		return ChargeResult{Reason: "limit"}, GatewayError{Code: "declined", OrderID: req.OrderID}
	}
	return ChargeResult{Reference: "ref-" + req.OrderID, Approved: true}, nil
}
