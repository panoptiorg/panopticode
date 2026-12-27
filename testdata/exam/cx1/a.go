package cx1

import (
	"context"
	"example.com/exam/api"
)

type k1 struct{}
type k2 struct{}

func T_ctxEmptyStructKeys() {
	ctx := context.WithValue(context.Background(), k1{}, api.Remote())
	ctx = context.WithValue(ctx, k2{}, "b")
	api.Log(nil, "k2", ctx.Value(k2{}))
}
