package delivery

import (
	"context"
	"errors"
	"fmt"

	"example.com/exam/api"
)

type slotRequest struct {
	Address string
	Comment string
	Entry   string
	Floor   int
}

var errNoSlots = errors.New("no slots")

type slotClient struct {
	full     bool
	endpoint string
}

func (c *slotClient) reserve(r slotRequest) (id string, err error) {
	defer func() {
		if err != nil {
			err = fmt.Errorf("reserve at %s for %s: %w", c.endpoint, r.Address, err)
		}
	}()
	if c.full {
		return "", errNoSlots
	}
	return "slot for " + r.Comment, nil
}

// TReserveFails wraps the address into the error on failure.
func TReserveFails() {
	c := &slotClient{full: true, endpoint: api.Remote()}
	var req slotRequest
	req.Address = api.Remote()
	req.Comment = api.Remote()
	id, err := c.reserve(req)
	api.Log(context.Background(), "slot", id)
	api.Log(context.Background(), "reserve failed", err)
}

// TReserveSucceeds answers with the comment and no error.
func TReserveSucceeds() {
	c := &slotClient{endpoint: api.Remote()}
	req := slotRequest{
		Address: api.Remote(),
		Comment: api.Remote(),
	}
	id, err := c.reserve(req)
	api.Log(context.Background(), "slot", id)
	api.Log(context.Background(), "error", err)
}

func safeQuote(f func() string) (out string) {
	defer func() {
		if r := recover(); r != nil {
			out = fmt.Sprint("recovered: ", r)
		}
	}()
	return f()
}

// TRecoveredPanic turns a panic of the tariff engine into a text.
func TRecoveredPanic() {
	zone := api.Remote()
	weight := api.Remote()
	a := safeQuote(func() string {
		_ = weight
		panic("unknown zone " + zone)
	})
	b := safeQuote(func() string { return "weight " + weight })
	api.Log(context.Background(), "first", a)
	api.Log(context.Background(), "second", b)
}

// TDefaultMethod replaces an unknown delivery code by the default.
func TDefaultMethod() {
	names := map[string]string{
		"door": api.Remote(),
		"post": api.Remote(),
	}
	pick := func(code string) string {
		if v, ok := names[code]; ok {
			return v
		}
		return "pickup"
	}
	api.Log(context.Background(), "door", pick("door"))
	api.Log(context.Background(), "drone", pick("drone"))
	delete(names, "door")
	api.Log(context.Background(), "door removed", pick("door"))
}
