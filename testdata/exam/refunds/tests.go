package refunds

import (
	"errors"
	"fmt"

	"example.com/exam/api"
	"example.com/exam/refunds/saga"
)

func ok(*saga.Refund) error { return nil }

func TCompensationLog() {
	var undone []string
	r := &saga.Refund{ID: "r1", OrderID: api.Remote(),
		Account: api.Remote(),
		Reason:  api.Remote()}
	err := saga.Run(r,
		saga.Step{Name: "reserve", Do: ok, Undo: func(r *saga.Refund) error {
			undone = append(undone, "release order "+r.OrderID)
			return nil
		}},
		saga.Step{Name: "payout", Do: func(*saga.Refund) error { return saga.ErrRejected }},
	)
	api.Log(nil, "compensations", undone)
	api.Log(nil, "saga result", err)
}

func TStepErrorUnwrap() {
	r := &saga.Refund{ID: api.Remote(),
		Account: api.Remote()}
	err := saga.Run(r, saga.Step{Name: "debit", Do: func(r *saga.Refund) error {
		return fmt.Errorf("account %s: %w", r.Account, saga.ErrRejected)
	}})
	var se *saga.StepError
	if errors.As(err, &se) {
		api.Log(nil, "failed step", se.Step)
		api.Log(nil, "failed cause", se.Err)
	}
	if errors.Is(err, saga.ErrRejected) {
		api.Log(nil, "rejected refund", r.ID)
	}
}

func TPanicRecovered() {
	r := &saga.Refund{ID: api.Remote(),
		Reason: api.Remote()}
	card := api.Remote()
	err := saga.Run(r, saga.Step{Name: "lookup", Do: func(r *saga.Refund) error {
		var limits map[string]int
		limits[card] = r.Amount
		return nil
	}})
	if err != nil {
		api.Log(nil, "refund crashed", err)
		api.Log(nil, "refund reason", r.Reason)
	}
}

type limitExceeded struct {
	holder string
	limit  int
}

func TCustomPanicValue() {
	holder := api.Remote()
	manager := api.Remote()
	r := &saga.Refund{ID: "r4", Amount: 900}
	err := saga.Run(r, saga.Step{Name: "limit", Do: func(r *saga.Refund) error {
		if r.Amount > 500 {
			panic(limitExceeded{holder: holder, limit: 500})
		}
		r.Reason = manager
		return nil
	}})
	api.Log(nil, "limit result", err)
	api.Log(nil, "reason on refund", r.Reason)
}

func TStepsEnrichRefund() {
	r := &saga.Refund{ID: "r5", Reason: api.Remote()}
	lookup := saga.Step{Name: "lookup", Do: func(r *saga.Refund) error {
		r.Account = api.Remote()
		return nil
	}}
	sanitize := saga.Step{Name: "sanitize", Do: func(r *saga.Refund) error {
		r.Reason = "customer request"
		return nil
	}}
	if err := saga.Run(r, lookup, sanitize); err != nil {
		return
	}
	api.Log(nil, "refund account", r.Account)
	api.Log(nil, "refund reason", r.Reason)
}

func TUndoRedacts() {
	r := &saga.Refund{ID: "r6", Account: api.Remote(),
		OrderID: api.Remote()}
	err := saga.Run(r,
		saga.Step{Name: "hold", Do: ok, Undo: func(r *saga.Refund) error {
			r.Account = ""
			return fmt.Errorf("hold of order %s stays", r.OrderID)
		}},
		saga.Step{Name: "send", Do: func(*saga.Refund) error { return saga.ErrRejected }},
	)
	api.Log(nil, "after rollback", *r)
	api.Log(nil, "rollback error", err)
}

type decision interface {
	apply(r saga.Refund) saga.Refund
}

type approve struct{ approver string }

type reject struct{ comment string }

func (a approve) apply(r saga.Refund) saga.Refund {
	r.Reason = "approved by " + a.approver
	return r
}

func (d reject) apply(r saga.Refund) saga.Refund {
	r.Reason = d.comment
	r.Account = ""
	return r
}

func TDecisionObjects() {
	base := saga.Refund{ID: "r7", Account: api.Remote(),
		Reason: api.Remote()}
	decisions := map[string]decision{
		"yes": approve{approver: api.Remote()},
		"no":  reject{comment: api.Remote()},
	}
	accepted := decisions["yes"].apply(base)
	declined := decisions["no"].apply(base)
	api.Log(nil, "accepted", accepted)
	api.Log(nil, "declined", declined)
	api.Log(nil, "original reason", base.Reason)
}

// queue is a small work queue of refunds.
type queue struct {
	items []saga.Refund
}

func (q *queue) push(r saga.Refund) { q.items = append(q.items, r) }

func (q *queue) pop() (saga.Refund, bool) {
	if len(q.items) == 0 {
		return saga.Refund{}, false
	}
	head := q.items[0]
	q.items = q.items[1:]
	return head, true
}

func TQueueOrder() {
	q := &queue{}
	q.push(saga.Refund{ID: api.Remote()})
	q.push(saga.Refund{ID: api.Remote()})
	first, _ := q.pop()
	api.Log(nil, "processing", first.ID)
	second, _ := q.pop()
	api.Log(nil, "processing next", second.ID)
	empty, more := q.pop()
	api.Log(nil, "queue drained", empty, more)
}
