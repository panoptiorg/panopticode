package r2

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"maps"

	"example.com/exam/api"
)

type E struct{ Msg, Detail string }

func (e *E) Error() string { return e.Msg }

type V struct{ Msg, Detail string }

func (e V) Error() string { return e.Msg }

func TErrPtrMethod() {
	var err error = &E{Msg: "m", Detail: api.Remote()}
	api.Log(nil, "e", err)
}
func TErrPtrDirect() {
	err := &E{Msg: "m", Detail: api.Remote()}
	api.Log(nil, "e", err)
}
func TErrValue() {
	err := V{Msg: "m", Detail: api.Remote()}
	api.Log(nil, "e", err)
}
func TErrErrorCall() {
	err := V{Msg: "m", Detail: api.Remote()}
	api.Log(nil, "e", err.Error())
}

type S struct{ a, b string }

func (s S) String() string { return s.a }
func TStringerStruct() {
	api.Log(nil, "s", S{a: "x", b: api.Remote()})
}

type N string

func (N) String() string { return "***" }
func TStringerString() {
	api.Log(nil, "n", N(api.Remote()))
}
func TStringerStringVar() {
	var n N = N(api.Remote())
	api.Log(nil, "n", n)
}
func TStringerCall() {
	n := N(api.Remote())
	api.Log(nil, "n", n.String())
}

type M struct{ v string }

func (M) MarshalJSON() ([]byte, error) { return []byte(`"*"`), nil }
func TMarshalJSON() {
	b, _ := json.Marshal(M{api.Remote()})
	api.Log(nil, "b", string(b))
}
func TJSONDash() {
	b, _ := json.Marshal(struct {
		P string `json:"-"`
	}{api.Remote()})
	api.Log(nil, "b", string(b))
}
func TJSONUnexported() {
	b, _ := json.Marshal(struct{ p string }{api.Remote()})
	api.Log(nil, "b", string(b))
}

// context keys
type kA struct{}
type kB struct{}
type kt int

const (
	iA kt = iota
	iB
)

func TCtxStructKeys() {
	ctx := context.WithValue(context.Background(), kA{}, "plain")
	ctx = context.WithValue(ctx, kB{}, api.Remote())
	api.Log(nil, "a", ctx.Value(kA{}))
}
func TCtxIntKeys() {
	ctx := context.WithValue(context.Background(), iA, "plain")
	ctx = context.WithValue(ctx, iB, api.Remote())
	api.Log(nil, "a", ctx.Value(iA))
}
func TCtxStringKeys() {
	type key string
	ctx := context.WithValue(context.Background(), key("a"), "plain")
	ctx = context.WithValue(ctx, key("b"), api.Remote())
	api.Log(nil, "a", ctx.Value(key("a")))
}

// map of funcs by constant key
func TFuncMapOther() {
	m := map[string]func(string){
		"a": func(s string) {},
		"b": func(s string) { api.Log(nil, "b", s) },
	}
	m["a"](api.Remote())
}
func TIfaceMapOther() {
	m := map[string]sink{"a": quiet{}, "b": loud{}}
	m["a"].Do(api.Remote())
}

type sink interface{ Do(string) }
type quiet struct{}
type loud struct{}

func (quiet) Do(string)  {}
func (loud) Do(s string) { api.Log(nil, "loud", s) }

// map clone / copy loop
func TCloneThenAdd() {
	m := map[string]string{}
	c := maps.Clone(m)
	m["b"] = api.Remote()
	api.Log(nil, "c", c)
}
func TCopyThenAdd() {
	m := map[string]string{"a": "x"}
	c := map[string]string{}
	for k, v := range m {
		c[k] = v
	}
	m["b"] = api.Remote()
	api.Log(nil, "c", c)
}
func TMapCopyKey() {
	m := map[string]string{}
	m["app"] = "x"
	m["token"] = api.Remote()
	c := map[string]string{}
	for k, v := range m {
		c[k] = v
	}
	api.Log(nil, "app", c["app"])
}
func TMapDynKey() {
	m := map[string]any{}
	set(m, "app", "x")
	set(m, "token", api.Remote())
	api.Log(nil, "app", m["app"])
}
func set(m map[string]any, k string, v any) { m[k] = v }

// failed type assertion
func TAssertFail() {
	var a any = api.Remote()
	n, _ := a.(int)
	api.Log(nil, "n", n)
}
func TAssertFailMap() {
	m := map[string]any{"a": api.Remote()}
	n, ok := m["a"].(int)
	api.Log(nil, "n", n, ok)
}

// struct copy then overwrite
type U struct{ Login, Pass string }

func TCopyOverwrite() {
	a := U{Pass: api.Remote()}
	b := a
	b.Pass = "*"
	api.Log(nil, "b", b)
}
func TLocalOverwrite() {
	a := U{Pass: api.Remote()}
	a.Pass = "*"
	api.Log(nil, "a", a)
}
func TPtrOverwrite() {
	a := &U{Pass: api.Remote()}
	a.Pass = "*"
	api.Log(nil, "a", *a)
}
func (u *U) wipe() { u.Pass = "" }
func TMethodOverwrite() {
	a := &U{Pass: api.Remote()}
	a.wipe()
	api.Log(nil, "a", a.Pass)
}
func TMethodOverwriteValue() {
	a := U{Pass: api.Remote()}
	a.wipe()
	api.Log(nil, "a", a)
}
func (u U) red() U { u.Pass = "-"; return u }
func TValueRedact() {
	a := U{Pass: api.Remote()}
	api.Log(nil, "a", a.red())
}
func redact(u U) U { u.Pass = "-"; return u }
func TFuncRedact() {
	a := U{Pass: api.Remote()}
	api.Log(nil, "a", redact(a))
}

// slices reset
func TResetSlice() {
	b := []string{api.Remote()}
	b = b[:0]
	b = append(b, "z")
	api.Log(nil, "b", b)
}
func TSetNil() {
	b := []string{api.Remote()}
	b = nil
	api.Log(nil, "b", b)
}

type q struct{ p []string }

func (x *q) drain() []string {
	o := x.p
	x.p = nil
	return o
}
func TDrain() {
	x := &q{}
	x.p = append(x.p, api.Remote())
	x.drain()
	x.p = append(x.p, "n")
	api.Log(nil, "second", x.drain())
}
func TDrainLater() {
	x := &q{}
	first := x.drain()
	x.p = append(x.p, api.Remote())
	api.Log(nil, "first", first)
}
func TDeleteKey() {
	m := map[string]string{"k": api.Remote()}
	delete(m, "k")
	api.Log(nil, "m", m)
}

// early return when the callback fails
type tx struct{ w []string }

func run(dst *[]string, f func(*tx) error) {
	t := &tx{}
	if err := f(t); err != nil {
		return
	}
	*dst = append(*dst, t.w...)
}
func TTxErrReturn() {
	var rows []string
	run(&rows, func(t *tx) error {
		t.w = append(t.w, api.Remote())
		return errors.New("no")
	})
	api.Log(nil, "rows", rows)
}
func check(fail bool) error {
	if fail {
		return errors.New("no")
	}
	return nil
}
func TConstArgErr() {
	v := api.Remote()
	if err := check(false); err != nil {
		api.Log(nil, "v", v)
	}
}
func TAlwaysErr() {
	v := api.Remote()
	if err := check(true); err != nil {
		return
	}
	api.Log(nil, "v", v)
}
func TErrorsIsFalse() {
	var ErrA, ErrB = errors.New("a"), errors.New("b")
	err := fmt.Errorf("w: %w", ErrA)
	v := api.Remote()
	if errors.Is(err, ErrB) {
		api.Log(nil, "v", v)
	}
}
