package p1

import (
	"errors"
	"fmt"
	"strings"

	"example.com/exam/api"
)

type User struct {
	Name  string
	Token string
}

func TOtherField() {
	u := &User{}
	u.Name = api.Remote()
	u.Token = api.Remote()
	api.Log(nil, "name", u.Name)
	api.Log(nil, "token", u.Token)
}

func TOtherObject() {
	a := &User{Name: api.Remote()}
	b := &User{Name: api.Remote()}
	api.Log(nil, "a", a.Name)
	api.Log(nil, "b", *b)
}

func TOtherKey() {
	m := map[string]string{}
	m["id"] = api.Remote()
	m["secret"] = api.Remote()
	api.Log(nil, "id", m["id"])
	api.Log(nil, "secret", m["secret"])
}

func TOverwrite() {
	v := api.Remote()
	api.Log(nil, "before", v)
	v = "none"
	api.Log(nil, "after", v)
}

func TOverwriteField() {
	u := &User{Name: api.Remote(), Token: api.Remote()}
	u.Token = "***"
	api.Log(nil, "u", *u)
}

func TDeleteKey() {
	m := map[string]string{"a": api.Remote(), "b": api.Remote()}
	delete(m, "a")
	api.Log(nil, "m", m)
}

func TWriteAfterRead() {
	u := &User{}
	api.Log(nil, "early", u.Name)
	u.Name = api.Remote()
	api.Log(nil, "late", u.Name)
}

func TStructCopy() {
	a := User{Name: "x"}
	b := a
	a.Name = api.Remote()
	b.Token = api.Remote()
	api.Log(nil, "a", a)
	api.Log(nil, "b", b)
}

func pick(u *User, f func(*User) string) string { return f(u) }

func TTwoCallbacks() {
	u := &User{Name: api.Remote(), Token: api.Remote()}
	n := pick(u, func(x *User) string { return x.Name })
	t := pick(u, func(x *User) string { return x.Token })
	api.Log(nil, "n", n)
	api.Log(nil, "t", t)
}

func apply(s string, f func(string) string) string { return f(s) }

func TIgnoreArg() {
	a := apply(api.Remote(), func(s string) string { return "const" })
	b := apply(api.Remote(), func(s string) string { return "p:" + s })
	api.Log(nil, "a", a)
	api.Log(nil, "b", b)
}

func ident(s string) string { return s }

func TTwoCallers() {
	a := ident(api.Remote())
	b := ident(api.Remote())
	api.Log(nil, "a", a)
	api.Log(nil, "b", b)
}

func wrap1(s string) string { return ident("w" + s) }
func wrap2(s string) string { return wrap1(s) }

func TDeepTwoCallers() {
	a := wrap2(api.Remote())
	b := wrap2("plain")
	c := wrap2(api.Remote())
	api.Log(nil, "a", a)
	api.Log(nil, "b", b)
	api.Log(nil, "c", c)
}

type Repo interface{ Get() string }
type realRepo struct{ v string }

func (r *realRepo) Get() string { return r.v }

type Service struct{ repo Repo }

func (s *Service) Show() string { return s.repo.Get() }

func TTwoServices() {
	a := &Service{repo: &realRepo{v: api.Remote()}}
	b := &Service{repo: &realRepo{v: api.Remote()}}
	api.Log(nil, "a", a.Show())
	api.Log(nil, "b", b.Show())
}

type constRepo struct{}

func (constRepo) Get() string { return "const" }

type echoRepo struct{ last string }

func (e *echoRepo) Get() string { return e.last }

func TFixedImpl() {
	e := &echoRepo{last: api.Remote()}
	a := &Service{repo: e}
	b := &Service{repo: constRepo{}}
	api.Log(nil, "a", a.Show())
	api.Log(nil, "b", b.Show())
}

const debugDump = false

func TConstFlag() {
	v := api.Remote()
	msg := "ok"
	if debugDump {
		msg = v
	}
	api.Log(nil, "msg", msg)
	api.Log(nil, "v", v)
}

type Mode int

const (
	ModeSafe Mode = iota
	ModeFull
)

func render(m Mode, s string) string {
	switch m {
	case ModeFull:
		return s
	default:
		return "hidden"
	}
}

func TConstEnum() {
	a := render(ModeSafe, api.Remote())
	b := render(ModeFull, api.Remote())
	api.Log(nil, "a", a)
	api.Log(nil, "b", b)
}

func redact(s string, hide bool) string {
	if hide {
		return "***"
	}
	return s
}

func TBoolArg() {
	a := redact(api.Remote(), true)
	b := redact(api.Remote(), false)
	api.Log(nil, "a", a)
	api.Log(nil, "b", b)
}

func early(s string) string {
	out := "none"
	if len(s) > 0 {
		return out
	}
	out = s
	return out
}

func load(fail bool) (string, error) {
	s := api.Remote()
	if fail {
		return "", errors.New("bad " + s)
	}
	return s, nil
}

func TErrorPath() {
	v, err := load(false)
	api.Log(nil, "v", v)
	api.Log(nil, "err", err)
}

func TErrorPathFail() {
	v, err := load(true)
	api.Log(nil, "v", v)
	api.Log(nil, "err", err)
}

func validate(s string) error {
	if s == "" {
		return errors.New("empty")
	}
	return nil
}

func TValidateErr() {
	v := api.Remote()
	err := validate(v)
	api.Log(nil, "err", err)
	api.Log(nil, "v", v)
}

func TLenAndCompare() {
	v := api.Remote()
	n := len(v)
	same := v == "x"
	idx := strings.Index(v, ":")
	api.Log(nil, "n", n, same, idx)
}

func TBranchOnly() {
	v := api.Remote()
	kind := "other"
	if strings.HasPrefix(v, "<SRC") {
		kind = "src"
	}
	api.Log(nil, "kind", kind)
	api.Log(nil, "v", v)
}

func fakeHash(s string) string {
	h := 0
	for _, c := range s {
		h = h*31 + int(c)
	}
	return fmt.Sprintf("%08x", h)
}

func TFakeHash() {
	v := api.Remote()
	h := fakeHash(v)
	api.Log(nil, "h", h)
	api.Log(nil, "v", v)
}

func TErrorfNoArg() {
	v := api.Remote()
	e1 := fmt.Errorf("load %d bytes", len(v))
	e2 := fmt.Errorf("load %s", v)
	api.Log(nil, "e1", e1)
	api.Log(nil, "e2", e2)
}

func TFormatPick() {
	u := &User{Name: api.Remote(), Token: api.Remote()}
	s := fmt.Sprintf("user %s", u.Name)
	api.Log(nil, "s", s)
}

func TBuilder() {
	var a, b strings.Builder
	a.WriteString(api.Remote())
	b.WriteString(api.Remote())
	api.Log(nil, "a", a.String())
	api.Log(nil, "b", b.String())
}
