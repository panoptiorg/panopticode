// Package north adapts the North Bank API, which speaks in key-value forms.
package north

import (
	"context"
	"errors"

	"example.com/exam/api"
	"example.com/exam/bank/money"
)

type Form map[string]string

type Client struct {
	Token string
	Post  func(path string, f Form) Form
}

func (c Client) Name() string { return "north" }

var ErrRejected = errors.New("north: rejected")

func (c Client) Charge(ctx context.Context, p money.Payment) (money.Result, error) {
	f := Form{}
	f["auth"] = c.Token
	f["order"] = p.ID
	f["acct"] = p.Payer.Account
	f["who"] = p.Payer.Name
	f["sum"] = p.Amount.String()
	ans := c.Post("/v2/charge", f)
	api.Log(ctx, "north charge sent", "order", f["order"], "sum", f["sum"])
	if ans["code"] != "00" {
		return money.Result{Status: "declined", Message: ans["text"]}, ErrRejected
	}
	return money.Result{ProviderID: ans["ref"], Status: "done"}, nil
}
