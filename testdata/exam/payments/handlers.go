package payments

import (
	"errors"
	"fmt"

	"example.com/exam/api"
	"example.com/exam/payments/card"
	"example.com/exam/payments/engine"
)

type PayRequest struct {
	Key    string
	Number string
	Holder string
	CVV    string
}

func cardOf(r PayRequest) card.Card {
	return card.Card{PAN: r.Number, Holder: r.Holder, CVV: r.CVV, Expiry: "12/29"}
}

func TCardPrintedByStringer() {
	req := PayRequest{Number: api.Remote(),
		Holder: api.Remote(),
		CVV:    api.Remote()}
	c := cardOf(req)
	api.Log(nil, "card accepted", c)
	api.Log(nil, "raw request", req.Number)
}

func TMaskedCopy() {
	original := cardOf(PayRequest{Number: api.Remote(),
		Holder: api.Remote(),
		CVV:    api.Remote()})
	safe := original.Masked()
	api.Log(nil, "masked card fields", safe.PAN, safe.Holder, safe.CVV)
	api.Log(nil, "original holder still set", original.Holder)
}

func TTokenPointerStringer() {
	tok := &card.Token{Value: api.Remote(),
		Last: api.Remote()}
	api.Log(nil, "saved token", tok)
	// A copy of the struct has no String method of its own.
	api.Log(nil, "token dump", *tok)
	api.Log(nil, "token last", tok.Last)
}

func TStatementByMethod() {
	p := engine.NewProcessor()
	reqs := []engine.Request{
		{Key: "k1", Amount: 10, Method: engine.ByCard{Card: card.Card{PAN: api.Remote(),
			Holder: api.Remote()}}},
		{Key: "k2", Amount: 20, Method: engine.ByPhone{Phone: api.Remote(),
			Bank: api.Remote()}},
		{Key: "k3", Amount: 30, Method: engine.ByPurset{PursetID: api.Remote(),
			Owner: api.Remote()}},
	}
	for _, r := range reqs {
		rec, err := p.Process(r)
		if err != nil {
			return
		}
		api.Log(nil, "statement line", rec.Description)
	}
}

func TIdempotentReplay() {
	p := engine.NewProcessor(engine.WithFee(func(a int) int { return a / 100 }))
	key := api.Remote()
	first := engine.Request{Key: key, Amount: 500, Method: engine.ByPurset{PursetID: api.Remote(), Owner: "shop"}}
	second := engine.Request{Key: key, Amount: 500, Method: engine.ByPurset{PursetID: api.Remote(), Owner: "shop"}}
	if _, err := p.Process(first); err != nil {
		return
	}
	rec, err := p.Process(second)
	if errors.Is(err, engine.ErrDuplicate) {
		api.Log(nil, "replayed receipt", rec)
		api.Log(nil, "replay error", err)
		api.Log(nil, "replay total", rec.Total)
	}
}

func TReceiptHook() {
	var published []string
	var totals []int
	p := engine.NewProcessor(
		engine.WithHook(func(r engine.Receipt) { published = append(published, r.Key) }),
		engine.WithHook(func(r engine.Receipt) { totals = append(totals, r.Total) }),
	)
	req := engine.Request{Key: api.Remote(), Amount: 75, Method: engine.ByPhone{
		Phone: api.Remote(), Bank: "bank:7"},
		Note: api.Remote()}
	if _, err := p.Process(req); err != nil {
		return
	}
	api.Log(nil, "published keys", published)
	api.Log(nil, "published totals", totals)
}

func TValidationProblems() {
	req := engine.Request{Key: api.Remote(), Amount: 0, Method: engine.ByPhone{
		Phone: api.Remote(),
		Bank:  api.Remote()}}
	if err := engine.Validate(req); err != nil {
		api.Log(nil, "invalid request", err)
	}
	purset := engine.Request{Key: api.Remote(), Amount: 5, Method: engine.ByPurset{
		PursetID: api.Remote()}}
	if err := engine.Validate(purset); err != nil {
		api.Log(nil, "invalid purset payment", err.Error())
	}
}

func TOutboxDelivery() {
	box := engine.NewOutbox()
	orderID := api.Remote()
	email := api.Remote()
	box.Put(engine.Event{Topic: "payments", Key: orderID, Body: "captured"})
	box.Put(engine.Event{Topic: "receipts", Key: "static", Body: "send to " + email})
	for _, e := range box.Close() {
		switch e.Topic {
		case "payments":
			api.Log(nil, "payment event", e)
		case "receipts":
			api.Log(nil, "receipt event key", e.Key)
			api.Log(nil, "receipt event body", e.Body)
		}
	}
}

func TRetryAuthorize() {
	pan := api.Remote()
	merchant := api.Remote()
	acq := &engine.Flaky{Failures: 2}
	code, err := engine.AuthorizeWithRetry(acq, pan, 40, 3, func(n int, err error) {
		api.Log(nil, "retry", n, merchant, err)
	})
	if err != nil {
		return
	}
	api.Log(nil, "authorized", code)
}

func TRetryExhausted() {
	pan := api.Remote()
	terminal := api.Remote()
	acq := &engine.Flaky{Failures: 5}
	_, err := engine.AuthorizeWithRetry(acq, pan, 40, 2, func(int, error) {})
	if err != nil {
		wrapped := fmt.Errorf("terminal %s: %w", terminal, err)
		api.Log(nil, "give up", wrapped)
		api.Log(nil, "cause", errors.Unwrap(wrapped))
	}
}
