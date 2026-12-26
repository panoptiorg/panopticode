package flow

import (
	"errors"

	"example.com/exam/flow/fsm"
)

type State string

type Trigger string

const (
	Draft     State = "draft"
	Placed    State = "placed"
	Paid      State = "paid"
	Cancelled State = "cancelled"

	Place  Trigger = "place"
	Pay    Trigger = "pay"
	Cancel Trigger = "cancel"
)

type Order struct {
	Address string
	Card    string
	Reason  string
	Comment string
}

type placeCmd struct{ Address, Comment string }

type payCmd struct {
	Card   string
	Amount int
}

type cancelCmd struct{ Reason string }

func mask(string) string { return "****" }

func rules(blockPayments bool) []fsm.Rule[State, Trigger, Order] {
	return []fsm.Rule[State, Trigger, Order]{
		{From: Draft, On: Place, To: Placed, Do: func(o *Order, p any) error {
			c := p.(placeCmd)
			o.Address, o.Comment = c.Address, c.Comment
			return nil
		}},
		{From: Placed, On: Pay, To: Paid,
			Guard: func(*Order, any) bool { return !blockPayments },
			Do: func(o *Order, p any) error {
				o.Card = p.(payCmd).Card
				return nil
			}},
		{From: Placed, On: Cancel, To: Cancelled, Do: func(o *Order, p any) error {
			switch c := p.(type) {
			case cancelCmd:
				o.Reason = c.Reason
			case string:
				o.Reason = "legacy"
			default:
				return errors.New("bad cancel command")
			}
			return nil
		}},
	}
}

func newOrder(blockPayments bool) *fsm.Machine[State, Trigger, Order] {
	return fsm.New(Draft, &Order{}, rules(blockPayments)...)
}

func place(address, comment string) fsm.Event[Trigger] {
	return fsm.Event[Trigger]{Name: Place, Payload: placeCmd{Address: address, Comment: comment}}
}

func pay(card string) fsm.Event[Trigger] {
	return fsm.Event[Trigger]{Name: Pay, Payload: payCmd{Card: card, Amount: 100}}
}

func cancel(payload any) fsm.Event[Trigger] {
	return fsm.Event[Trigger]{Name: Cancel, Payload: payload}
}
