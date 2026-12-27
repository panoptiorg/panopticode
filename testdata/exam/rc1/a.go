package rc1

import (
	"example.com/exam/api"
)

func T_recoverInline() {
	defer func() {
		r := recover()
		api.Log(nil, "r", r)
	}()
	panic(api.Remote())
}
