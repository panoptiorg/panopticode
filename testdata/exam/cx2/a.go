package cx2

import (
	"context"
	"example.com/exam/api"
)

type k int

func T_ctxMissingKey() {
	ctx := context.WithValue(context.Background(), k(1), api.Remote())
	api.Log(nil, "miss", ctx.Value(k(2)))
}
