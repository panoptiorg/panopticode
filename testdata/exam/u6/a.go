package u6

import (
	"errors"
	"fmt"

	"example.com/exam/api"
)

type Svc struct{ debug bool }

func (s *Svc) Do(v string) {
	if s.debug {
		api.Log(nil, "dbg", v)
	}
}

func NewSvc() *Svc { return &Svc{} }

func TFlagCtor() { NewSvc().Do(api.Remote()) }

type Repo interface{ Get() error }
type repo struct{ fail bool }

func (r *repo) Get() error {
	v := api.Remote()
	if r.fail {
		return errors.New("q " + v)
	}
	return nil
}

func TFlagIface() {
	var r Repo = &repo{}
	api.Log(nil, "e", r.Get())
}

type Svc2 struct{ r Repo }

func TFlagIfaceField() {
	s := &Svc2{r: &repo{}}
	err := s.r.Get()
	if err != nil {
		api.Log(nil, "e", err)
	}
}

func get(fail bool) (string, error) {
	v := api.Remote()
	if fail {
		return "", fmt.Errorf("q %s", v)
	}
	return v, nil
}

func TFlagParamErr() {
	_, err := get(false)
	if err != nil {
		api.Log(nil, "e", err)
	}
}

type Dbg struct{ on bool }

func (d Dbg) Do(v string) {
	if d.on {
		api.Log(nil, "d", v)
	}
}

func TFlagValue() { Dbg{}.Do(api.Remote()) }
