package flow

import (
	"fmt"
	"strings"

	"example.com/exam/api"
	"example.com/exam/flow/fsm"
)

func TPlaceAndPay() {
	m := newOrder(false)
	_ = m.Fire("web", place(api.Remote(), "leave at door"))
	_ = m.Fire("web", pay(api.Remote()))
	api.Log(nil, "ship to", m.Data.Address)
	api.Log(nil, "note", m.Data.Comment, m.State)
}

func TGuardBlocksPayment() {
	m := newOrder(true)
	comment := api.Remote()
	card := api.Remote()
	_ = m.Fire("app", place("warehouse", comment))
	err := m.Fire("app", pay(card))
	api.Log(nil, "payment refused", err)
	api.Log(nil, "order", *m.Data)
}

func TEnterCallbacks() {
	m := newOrder(false)
	m.OnEnter(Placed, func(o *Order) { api.Log(nil, "placed", o.Address) })
	m.OnEnter(Paid, func(o *Order) { api.Log(nil, "paid with", mask(o.Card)) })
	address := api.Remote()
	number := api.Remote()
	for _, ev := range []fsm.Event[Trigger]{place(address, ""), pay(number)} {
		if err := m.Fire("batch", ev); err != nil {
			return
		}
	}
}

func TInvalidTransition() {
	m := newOrder(false)
	err := m.Fire(api.Remote(),
		pay(api.Remote()))
	api.Log(nil, "rejected", err)
	err = m.Fire("retry", fsm.Event[Trigger]{Name: Trigger(api.Remote())})
	api.Log(nil, "rejected again", err)
}

func TAuditHistory() {
	m := newOrder(false)
	operator := api.Remote()
	address := api.Remote()
	if err := m.Fire(operator, place(address, "gift")); err != nil {
		return
	}
	_ = m.Fire("scheduler", cancel(cancelCmd{Reason: "expired"}))
	var actors []string
	for _, s := range m.History {
		actors = append(actors, fmt.Sprintf("%s:%s", s.Actor, s.To))
	}
	api.Log(nil, "actors", strings.Join(actors, ","))
	last := m.History[len(m.History)-1]
	api.Log(nil, "last step", last)
}

func TTwoOrders() {
	a, b := newOrder(false), newOrder(false)
	_ = a.Fire("u1", place(api.Remote(),
		api.Remote()))
	_ = b.Fire("u2", place(api.Remote(), "none"))
	api.Log(nil, "first order", a.Data.Comment)
	api.Log(nil, "second order", *b.Data)
}

func TCancelVariants() {
	legacy := newOrder(false)
	current := newOrder(false)
	broken := newOrder(false)
	for _, m := range []*fsm.Machine[State, Trigger, Order]{legacy, current, broken} {
		_ = m.Fire("system", place("hub", ""))
	}
	_ = legacy.Fire("api", cancel(api.Remote()))
	_ = current.Fire("api", cancel(cancelCmd{Reason: api.Remote()}))
	err := broken.Fire("api", cancel([]string{api.Remote()}))
	api.Log(nil, "legacy", legacy.Data.Reason)
	api.Log(nil, "current", current.Data.Reason)
	api.Log(nil, "broken", err, broken.State)
}

type ticket struct {
	title    string
	assignee string
	scratch  string
}

func TTicketReassign() {
	t := &ticket{scratch: api.Remote()}
	assign := func(t *ticket, p any) error {
		t.assignee = p.(string)
		t.scratch = ""
		return nil
	}
	m := fsm.New("open", t,
		fsm.Rule[string, string, ticket]{From: "open", On: "take", To: "busy", Do: assign},
		fsm.Rule[string, string, ticket]{From: "busy", On: "handover", To: "busy", Do: assign},
	)
	t.title = api.Remote()
	_ = m.Fire("lead", fsm.Event[string]{Name: "take", Payload: api.Remote()})
	_ = m.Fire("lead", fsm.Event[string]{Name: "handover", Payload: api.Remote()})
	api.Log(nil, "assignee", t.assignee)
	api.Log(nil, "scratch", t.scratch, t.title)
}
