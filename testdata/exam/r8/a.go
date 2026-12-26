package r8

import (
	"errors"
	"fmt"

	"example.com/exam/api"
)

type E struct{ Msg, Detail string }

func (e *E) Error() string { return "e" }

func TAsDirect() {
	var err error = &E{Msg: api.Remote(),
		Detail: "d"}
	var e *E
	if errors.As(err, &e) {
		api.Log(nil, "d", e.Detail)
	}
}
func TAsWrapped() {
	err := fmt.Errorf("x: %w", &E{Msg: api.Remote(),
		Detail: "d"})
	var e *E
	if errors.As(err, &e) {
		api.Log(nil, "d", e.Detail)
	}
}
func TAssertDirect() {
	var err error = &E{Msg: api.Remote(),
		Detail: "d"}
	if e, ok := err.(*E); ok {
		api.Log(nil, "d", e.Detail)
	}
}
func TFlagVar() {
	v := api.Remote()
	if verbose {
		api.Log(nil, "v", v)
	}
}

var verbose = false

func TPrivFields() {
	var b E
	b.Msg = api.Remote()
	b.Detail = api.Remote()
	api.Log(nil, "d", b.Detail)
}
