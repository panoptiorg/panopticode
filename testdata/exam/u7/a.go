package u7

import (
	"fmt"

	"example.com/exam/api"
)

type O struct{ ID string }

type Repo interface{ Get() (*O, error) }
type pg struct{ fail bool }

func (r *pg) Get() (*O, error) {
	o := &O{ID: api.Remote()}
	if r.fail {
		return nil, fmt.Errorf("q %s", o.ID)
	}
	return o, nil
}

type Svc struct {
	repo  Repo
	debug bool
}

func NewSvc(r Repo) *Svc { return &Svc{repo: r} }

func (s *Svc) Handle() {
	o, err := s.repo.Get()
	if err != nil {
		api.Log(nil, "err", err)
		return
	}
	if s.debug {
		api.Log(nil, "debug", *o)
	}
	api.Log(nil, "id", o.ID)
}

func TServiceDebugOff() { NewSvc(&pg{}).Handle() }

type S2 struct{ debug bool }

func newS2() *S2 { return &S2{} }
func (s *S2) Handle(v string) {
	if s.debug {
		api.Log(nil, "debug2", v)
	}
}

func TDebugOnly() { newS2().Handle(api.Remote()) }
