package delivery

import (
	"context"
	"fmt"
	"strings"

	"example.com/exam/api"
)

type shipment struct {
	Order     string
	Recipient string
	Phone     string
	Method    method
}

type method interface {
	describe(s shipment) string
}

type courier struct{ Name string }

func (c courier) describe(s shipment) string {
	return fmt.Sprintf("courier %s to %s", c.Name, s.Recipient)
}

type locker struct{ Cell string }

func (l locker) describe(s shipment) string {
	return "locker " + l.Cell + " for order " + s.Order
}

// TCourierText puts the recipient into the courier text.
func TCourierText() {
	s := shipment{
		Order:     api.Remote(),
		Recipient: api.Remote(),
		Phone:     api.Remote(),
		Method:    courier{Name: "ivan"},
	}
	api.Log(context.Background(), "plan", s.Method.describe(s))
	api.Log(context.Background(), "order", s.Order)
}

// TLockerText leaves the recipient out of the locker text.
func TLockerText() {
	s := shipment{
		Order:     api.Remote(),
		Recipient: api.Remote(),
	}
	s.Method = locker{Cell: api.Remote()}
	text := s.Method.describe(s)
	api.Log(context.Background(), "plan", strings.ToUpper(text))
	who := "nobody"
	switch m := s.Method.(type) {
	case courier:
		who = s.Recipient
	case locker:
		who = m.Cell
	}
	api.Log(context.Background(), "where", who)
	api.Log(context.Background(), "method", "locker")
}
