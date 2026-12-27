package failures

import (
	"errors"
	"fmt"
	"strconv"

	"example.com/exam/api"
	"example.com/exam/failures/errx"
)

func loadUser(id string) error {
	return errx.New(errx.NotFound, "user "+id+" is absent")
}

func TWrappedChain() {
	id := api.Remote()
	trace := api.Remote()
	err := errx.Wrap(loadUser(id), errx.Internal, "profile page").With("trace", trace)
	api.Log(nil, "failure", err.Error())
	api.Log(nil, "code", errx.CodeOf(err), err.Message)
}

func TPublicResponse() {
	dsn := api.Remote()
	query := api.Remote()
	internal := errx.Wrap(errors.New("dial "+dsn), errx.Internal, "storage down")
	invalid := errx.New(errx.Invalid, "bad query "+query)
	api.Log(nil, "reply 500", errx.Public(internal))
	api.Log(nil, "reply 400", errx.Public(invalid))
}

func TMergedFields() {
	inner := errx.New(errx.Invalid, "amount").
		With("account", api.Remote()).
		With("user", api.Remote())
	outer := errx.Wrap(inner, errx.Invalid, "transfer").With("user", "system")
	fields := errx.FieldsOf(outer)
	api.Log(nil, "account", fields["account"])
	api.Log(nil, "user", fields["user"])
}

func TWithDoesNotMutate() {
	base := errx.New(errx.Invalid, "limit exceeded")
	first := base.With("card", api.Remote())
	second := base.With("card", api.Remote())
	api.Log(nil, "first", first.Fields)
	api.Log(nil, "second card", second.Fields["card"])
	api.Log(nil, "base", base.Fields, base.Error())
}

func TAsThroughFmt() {
	cause := errx.New(errx.NotFound, api.Remote()).
		With("key", api.Remote())
	err := fmt.Errorf("handler: %w", fmt.Errorf("repo: %w", cause))
	var target *errx.Error
	if errors.As(err, &target) {
		api.Log(nil, "found", target.Message)
		api.Log(nil, "found code", target.Code)
	}
}

type fieldError struct {
	Field string
	Value string
}

func (f fieldError) Error() string { return f.Field + " rejects " + f.Value }

func TJoinedErrors() {
	err := errors.Join(
		fieldError{Field: "email", Value: api.Remote()},
		fieldError{Field: "phone", Value: api.Remote()},
	)
	var fe fieldError
	if errors.As(err, &fe) {
		api.Log(nil, "first invalid", fe.Value)
	}
	api.Log(nil, "all invalid", err)
}

var ErrExpired = errors.New("session expired")

func checkSession(token string, expired bool) error {
	if expired {
		return ErrExpired
	}
	return fmt.Errorf("unknown token %q", token)
}

func TSentinel() {
	a := checkSession(api.Remote(), true)
	b := checkSession(api.Remote(), false)
	for _, err := range []error{a, b} {
		switch {
		case errors.Is(err, ErrExpired):
			api.Log(nil, "expired", err)
		default:
			api.Log(nil, "denied", err)
		}
	}
}

func TRecoveredPanic() {
	payload := api.Remote()
	operator := api.Remote()
	err := errx.Safe(func() error {
		var rows map[string]int
		if rows == nil {
			panic("cannot store " + payload)
		}
		return errors.New(operator)
	})
	api.Log(nil, "recovered", errx.FieldsOf(err)["value"])
	api.Log(nil, "summary", err)
}

type collector struct{ byCode map[errx.Code][]string }

func (c *collector) Add(err error) {
	var e *errx.Error
	if errors.As(err, &e) {
		c.byCode[e.Code] = append(c.byCode[e.Code], e.Message)
	}
}

func TCollectByCode() {
	c := &collector{byCode: map[errx.Code][]string{}}
	c.Add(errx.New(errx.Invalid, api.Remote()))
	c.Add(errx.New(errx.NotFound, api.Remote()))
	c.Add(errors.New(api.Remote()))
	api.Log(nil, "invalid", c.byCode[errx.Invalid])
	api.Log(nil, "internal", c.byCode[errx.Internal])
}

func TParseErrorEchoesInput() {
	quantity := api.Remote()
	comment := api.Remote()
	_, err := strconv.Atoi(quantity)
	wrapped := errx.Wrap(err, errx.Invalid, "quantity").With("comment", comment)
	api.Log(nil, "parse", wrapped)
	api.Log(nil, "client sees", errx.Public(wrapped).Body)
}
