package er1

import (
	"errors"
	"example.com/exam/api"
	"fmt"
)

type denied struct{ user, token string }

func (e *denied) Error() string { return "denied " + e.user }

func T_msg() {
	var e error = &denied{user: "bob", token: api.Remote()}
	api.Log(nil, "msg", e.Error())
}

type l interface{ Label() string }

func (e *denied) Label() string { return "denied " + e.user }

func T_otherIface() {
	var e l = &denied{user: "bob", token: api.Remote()}
	api.Log(nil, "msg", e.Label())
}

func T_asOtherType() {
	err := fmt.Errorf("x: %w", &other{k: api.Remote()})
	var d *denied
	if errors.As(err, &d) {
		api.Log(nil, "d", d.token)
	}
}

type other struct{ k string }

func (o *other) Error() string { return o.k }

func T_asSameOtherField() {
	err := fmt.Errorf("x: %w", &denied{user: "u", token: api.Remote()})
	var d *denied
	if errors.As(err, &d) {
		api.Log(nil, "user", d.user)
	}
}

type w struct {
	op  string
	err error
}

func (x *w) Error() string { return x.op + ": " + x.err.Error() }

func T_opOfWrapper() {
	var err error = &w{op: "read", err: errors.New(api.Remote())}
	var t *w
	if errors.As(err, &t) {
		api.Log(nil, "op", t.op)
	}
}

func T_unwrapCause() {
	base := errors.New("base")
	err := fmt.Errorf("load %s: %w", api.Remote(), base)
	api.Log(nil, "cause", errors.Unwrap(err).Error())
}
