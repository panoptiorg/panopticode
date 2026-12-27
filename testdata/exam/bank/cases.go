package bank

import (
	"context"

	"example.com/exam/api"
	"example.com/exam/bank/acme"
	"example.com/exam/bank/money"
	"example.com/exam/bank/north"
)

func TAcmeMapsHolderToRequest() {
	ctx := context.Background()
	var sent any
	c := &acme.Client{Call: func(req any) (string, int, string) {
		sent = req
		return "tx-1", 1, ""
	}}
	payer := money.Payer{
		Name:  api.Remote(),
		Phone: api.Remote(),
	}
	p := money.Payment{ID: "p1", Payer: payer, Amount: money.Amount{Minor: 100, Currency: "EUR"}}
	res, _ := c.Charge(ctx, p)
	api.Log(ctx, "acme wire", "req", sent)
	api.Log(ctx, "acme result", "res", res)
}

func TAcmeDeclineReason() {
	ctx := context.Background()
	g := NewGateway(&acme.Client{Call: func(any) (string, int, string) {
		return "tx-2", 2, api.Remote()
	}})
	res, err := g.Charge(ctx, "acme", money.Payment{ID: api.Remote()})
	if err != nil {
		return
	}
	api.Log(ctx, "declined", "reason", res.Message)
	api.Log(ctx, "declined", "tx", res.ProviderID, "status", res.Status)
}

func TNorthFormKeys() {
	ctx := context.Background()
	var seen north.Form
	c := north.Client{Token: api.Remote(), Post: func(_ string, f north.Form) north.Form {
		seen = f
		return north.Form{"code": "00", "ref": "n-7"}
	}}
	p := money.Payment{ID: api.Remote()}
	p.Payer.Account = api.Remote()
	res, err := c.Charge(ctx, p)
	api.Log(ctx, "account", "acct", seen["acct"])
	api.Log(ctx, "done", "res", res, "err", err)
}

func TFallbackToSecondBank() {
	ctx := context.Background()
	refusal := api.Remote()
	answer := api.Remote()
	first := north.Client{Token: "t", Post: func(string, north.Form) north.Form {
		return north.Form{"code": "05", "text": refusal}
	}}
	second := &acme.Client{Call: func(any) (string, int, string) {
		return answer, 1, ""
	}}
	g := NewGateway(first, second)
	res, used, _ := g.First(ctx, money.Payment{ID: "p9"})
	api.Log(ctx, "charged", "by", used, "ref", res.ProviderID)
	api.Log(ctx, "charged", "note", res.Message)
}

func TBothBanksRefuse() {
	ctx := context.Background()
	mk := func(text string) north.Client {
		return north.Client{Post: func(string, north.Form) north.Form {
			return north.Form{"code": "14", "text": text}
		}}
	}
	early := api.Remote()
	late := api.Remote()
	g := NewGateway(mk(early))
	g2 := NewGateway(mk(late))
	_, _, err := g.First(ctx, money.Payment{})
	_, name, err2 := g2.First(ctx, money.Payment{})
	api.Log(ctx, "first gateway", "err", err.Error())
	api.Log(ctx, "second gateway", "provider", name)
	api.Log(ctx, "second gateway", "err", err2)
}

type ledgerRow struct {
	Ref    string
	Holder string
	Memo   string
}

func rows(ps []money.Payment) []ledgerRow {
	out := make([]ledgerRow, 0, len(ps))
	for _, p := range ps {
		out = append(out, ledgerRow{Ref: p.ID, Holder: p.Payer.Name, Memo: "batch"})
	}
	return out
}

func TLedgerRowsFromPayments() {
	ctx := context.Background()
	ps := []money.Payment{
		{ID: "a", Payer: money.Payer{
			Name:  api.Remote(),
			Phone: api.Remote(),
		}},
		{
			ID:      api.Remote(),
			Purpose: api.Remote(),
		},
	}
	rs := rows(ps)
	api.Log(ctx, "first row", "holder", rs[0].Holder)
	api.Log(ctx, "second row ref", "ref", rs[1].Ref)
	api.Log(ctx, "memos", "a", rs[0].Memo, "b", rs[1].Memo)
}

type masked struct{ money.Payer }

func (m masked) redact() money.Payer {
	p := m.Payer
	p.Account = "****"
	p.Phone = ""
	return p
}

func TRedactPayerBeforeLog() {
	ctx := context.Background()
	orig := money.Payer{
		Name:    api.Remote(),
		Account: api.Remote(),
		Phone:   api.Remote(),
	}
	safe := masked{orig}.redact()
	api.Log(ctx, "payer", "safe", safe)
	api.Log(ctx, "payer account kept for transfer", "acct", orig.Account)
}

type auditing struct {
	Provider
	trail []string
}

func (a *auditing) Charge(ctx context.Context, p money.Payment) (money.Result, error) {
	a.trail = append(a.trail, p.Purpose)
	return a.Provider.Charge(ctx, p)
}

func TAuditingDecorator() {
	ctx := context.Background()
	inner := &acme.Client{Call: func(any) (string, int, string) { return "tx-3", 1, "ok" }}
	a := &auditing{Provider: inner}
	g := NewGateway(a)
	p := money.Payment{
		ID:      api.Remote(),
		Purpose: api.Remote(),
	}
	res, _ := g.Charge(ctx, a.Name(), p)
	api.Log(ctx, "trail", "items", a.trail)
	api.Log(ctx, "result", "res", res)
}
