package u8

import "example.com/exam/api"

type Svc struct {
	name  string
	debug bool
}

func NewSvc(n string) *Svc { return &Svc{name: n} }

func (s *Svc) Handle(v string) {
	if s.debug {
		api.Log(nil, "debug", v)
	}
}

func TCtorWithParam() { NewSvc("a").Handle(api.Remote()) }

type S3 struct {
	name  string
	debug bool
}

func (s *S3) Handle(v string) {
	if s.debug {
		api.Log(nil, "debug3", v)
	}
}

func TLitOtherField() { (&S3{name: "a"}).Handle(api.Remote()) }

type S4 struct{ debug bool }

func (s *S4) Handle(v string) {
	if s.debug {
		api.Log(nil, "debug4", v)
	}
}

func TLitEmpty() { (&S4{}).Handle(api.Remote()) }
