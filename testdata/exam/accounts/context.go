package accounts

import (
	"context"

	"example.com/exam/api"
)

type ctxKey int

const (
	requestIDKey ctxKey = iota
	sessionKey
)

type session struct {
	UserID string
	Secret string
}

func withRequest(ctx context.Context, requestID string, s session) context.Context {
	ctx = context.WithValue(ctx, requestIDKey, requestID)
	return context.WithValue(ctx, sessionKey, s)
}

func requestID(ctx context.Context) string {
	v, _ := ctx.Value(requestIDKey).(string)
	return v
}

func userID(ctx context.Context) string {
	s, ok := ctx.Value(sessionKey).(session)
	if !ok {
		return "anonymous"
	}
	return s.UserID
}

func TContextValues() {
	ctx := withRequest(context.Background(), api.Remote(), session{
		UserID: api.Remote(),
		Secret: api.Remote(),
	})
	api.Log(nil, "request started", requestID(ctx))
	api.Log(nil, "caller", userID(ctx))
	api.Log(nil, "anonymous caller", userID(context.Background()))
}
