package rc2

import (
	"example.com/exam/api"
	"fmt"
)

func run() (err error) {
	defer func() {
		if r := recover(); r != nil {
			err = fmt.Errorf("%v", r)
		}
	}()
	work(api.Remote())
	return nil
}

func work(s string) { panic("bad " + s) }

func T_recoverToError() {
	err := run()
	api.Log(nil, "err", err)
}
