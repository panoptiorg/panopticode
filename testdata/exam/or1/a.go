package or1

import (
	"context"
	"example.com/exam/api"
	"sync"
)

func T_onceValueCaptured() {
	s := api.Remote()
	get := sync.OnceValue(func() string { return s })
	r := get()
	api.Log(nil, "v", r)
}

type e struct{ s string }

func (x e) Error() string { return x.s }

func T_causeVar() {
	ctx, cancel := context.WithCancelCause(context.Background())
	cancel(e{api.Remote()})
	c := context.Cause(ctx)
	api.Log(nil, "cause", c)
}

func T_syncMapRange() {
	var m sync.Map
	m.Store("k", api.Remote())
	m.Range(func(k, v any) bool {
		api.Log(nil, "v", v)
		return true
	})
}
