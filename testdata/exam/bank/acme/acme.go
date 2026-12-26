// Package acme adapts the Acme acquiring API.
package acme

import (
	"context"

	"example.com/exam/bank/money"
)

type chargeRequest struct {
	MerchantRef string
	CardHolder  string
	IBAN        string
	Sum         int64
	Ccy         string
	Descriptor  string
}

type chargeResponse struct {
	TxID   string
	State  int
	Reason string
}

// Wire is the low level call of the provider.
type Wire func(req any) (txID string, state int, reason string)

type Client struct {
	Call Wire
}

func (c *Client) Name() string { return "acme" }

func (c *Client) Charge(ctx context.Context, p money.Payment) (money.Result, error) {
	req := toRequest(p)
	id, st, reason := c.Call(req)
	resp := chargeResponse{TxID: id, State: st, Reason: reason}
	return fromResponse(resp), nil
}

func toRequest(p money.Payment) chargeRequest {
	return chargeRequest{
		MerchantRef: p.ID,
		CardHolder:  p.Payer.Name,
		IBAN:        p.Payer.Account,
		Sum:         p.Amount.Minor,
		Ccy:         p.Amount.Currency,
		Descriptor:  p.Purpose,
	}
}

var states = map[int]string{0: "new", 1: "done", 2: "declined"}

func fromResponse(r chargeResponse) money.Result {
	return money.Result{ProviderID: r.TxID, Status: states[r.State], Message: r.Reason}
}
