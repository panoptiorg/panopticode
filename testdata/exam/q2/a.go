package q2

import (
	"context"
	"errors"
	"fmt"
	"net/http"
	"slices"
	"strings"
	"sync"
	"sync/atomic"

	"example.com/exam/api"
)

type keyA struct{}
type keyB struct{}

func TCtxTwoKeys() {
	ctx := context.WithValue(context.Background(), keyA{}, api.Remote())
	ctx = context.WithValue(ctx, keyB{}, "b")
	b, _ := ctx.Value(keyB{}).(string)
	api.Log(nil, "b", b)
}

func TCtxSeparate() {
	c1 := context.WithValue(context.Background(), keyA{}, api.Remote())
	c2 := context.WithValue(context.Background(), keyB{}, "b")
	b, _ := c2.Value(keyB{}).(string)
	a, _ := c1.Value(keyB{}).(string)
	api.Log(nil, "a", a, b)
}

type ck int

const (
	kUser ck = iota
	kTrace
)

func TCtxIotaKeys() {
	ctx := context.WithValue(context.Background(), kUser, api.Remote())
	ctx = context.WithValue(ctx, kTrace, "t")
	b, _ := ctx.Value(kTrace).(string)
	api.Log(nil, "b", b)
}

func TMapClearOnly() {
	m := map[string]string{"a": api.Remote()}
	clear(m)
	api.Log(nil, "m", m)
}

func TDeleteOnly() {
	m := map[string]string{"a": api.Remote()}
	delete(m, "a")
	api.Log(nil, "a", m["a"])
}

func TSliceTruncate() {
	s := []string{api.Remote()}
	s = s[:0]
	api.Log(nil, "s", s)
}

func TSliceConstIdx() {
	s := []string{api.Remote(), "z"}
	api.Log(nil, "tail", s[1:])
}

func TSliceElem1() {
	s := []string{api.Remote(), "z"}
	api.Log(nil, "s1", s[1])
}

func TArrElemOther() {
	var a [3]string
	a[0] = api.Remote()
	a[2] = "c"
	api.Log(nil, "2", a[2])
}

func TSlicePtrElems() {
	a, b := api.Remote(), api.Remote()
	s := []*string{&a, &b}
	api.Log(nil, "0", *s[0])
}

type O struct{ ID string }

func TPtrSliceElems() {
	s := []*O{{ID: api.Remote()}, {ID: api.Remote()}}
	api.Log(nil, "0", *s[0])
}

func TValSliceElems() {
	s := []O{{ID: api.Remote()}, {ID: api.Remote()}}
	api.Log(nil, "0", s[0])
}

func TPtrSliceElemField() {
	s := []*O{{ID: api.Remote()}, {ID: api.Remote()}}
	api.Log(nil, "0", s[0].ID)
}

func TPtrSliceVars() {
	a := &O{ID: api.Remote()}
	b := &O{ID: api.Remote()}
	s := []*O{a, b}
	api.Log(nil, "0", *s[0])
}

func TPtrMapElems() {
	s := map[string]*O{"a": {ID: api.Remote()}, "b": {ID: api.Remote()}}
	api.Log(nil, "a", *s["a"])
}

type St struct{ m map[string]string }

func (s *St) Put(k, v string)     { s.m[k] = v }
func (s *St) Get(k string) string { return s.m[k] }

func TStoreTwoKeys() {
	c := &St{m: map[string]string{}}
	c.Put("name", "n")
	c.Put("pass", api.Remote())
	api.Log(nil, "name", c.Get("name"))
}

func TStoreTwoKeysDirect() {
	c := &St{m: map[string]string{}}
	c.m["pass"] = api.Remote()
	api.Log(nil, "name", c.m["name"])
}

func put(m map[string]string, k, v string) { m[k] = v }

func TMapHelperKeys() {
	m := map[string]string{}
	put(m, "pass", api.Remote())
	api.Log(nil, "name", m["name"])
}

type MapStore map[string]string

func (s MapStore) Put(k, v string) { s[k] = v }

func TStoreTwoInstances() {
	a, b := &St{m: map[string]string{}}, &St{m: map[string]string{}}
	a.Put("1", api.Remote())
	b.Put("1", api.Remote())
	api.Log(nil, "a", a.Get("1"))
}

func NewSt() *St { return &St{m: map[string]string{}} }

func TStoreTwoCtor() {
	a, b := NewSt(), NewSt()
	a.Put("1", api.Remote())
	b.Put("1", api.Remote())
	api.Log(nil, "a", a.Get("1"))
}

type Ca struct{ v string }

func NewCa() *Ca { return &Ca{} }

func TFieldTwoCtor() {
	a, b := NewCa(), NewCa()
	a.v = api.Remote()
	b.v = api.Remote()
	api.Log(nil, "a", a.v)
}

func TAtomicOverwrite() {
	var a atomic.Value
	a.Store(api.Remote())
	a.Store("clean")
	api.Log(nil, "a", a.Load())
}

func TAtomicTwo() {
	var a, b atomic.Value
	a.Store("x")
	b.Store(api.Remote())
	api.Log(nil, "a", a.Load())
}

func TSyncMapKeys() {
	var m sync.Map
	m.Store("pw", api.Remote())
	v, _ := m.Load("name")
	api.Log(nil, "v", v)
}

func TCloneWrite() {
	s := []string{"a"}
	c := slices.Clone(s)
	s[0] = api.Remote()
	api.Log(nil, "c", c)
}

func TCloneWriteClone() {
	s := []string{"a"}
	c := slices.Clone(s)
	c[0] = api.Remote()
	api.Log(nil, "s", s)
}

func TAppendCopy() {
	s := []string{"a"}
	c := append([]string(nil), s...)
	c[0] = api.Remote()
	api.Log(nil, "s", s)
}

func TCopyBuiltin() {
	s := []string{"a"}
	c := make([]string, 1)
	copy(c, s)
	c[0] = api.Remote()
	api.Log(nil, "s", s)
}

func THeaderOtherKey() {
	h := http.Header{}
	h.Set("Authorization", api.Remote())
	api.Log(nil, "rid", h.Get("X-Request-Id"))
}

type Secret string

func (Secret) String() string { return "***" }

func TRedactedDirect() {
	s := Secret(api.Remote())
	api.Log(nil, "s", s)
}

type Cred struct{ v string }

func (Cred) String() string { return "***" }

func TRedactedStruct() {
	s := Cred{v: api.Remote()}
	api.Log(nil, "s", s)
}

type Cred2 struct{ v string }

func (c *Cred2) String() string { return "***" }

func TRedactedInField() {
	type W struct{ C *Cred2 }
	w := W{C: &Cred2{v: api.Remote()}}
	api.Log(nil, "w", *w.C)
}

type E struct{ secret string }

func (E) Error() string { return "failed" }

func TRedactedError() {
	var err error = E{secret: api.Remote()}
	api.Log(nil, "err", err)
}

func TRedactedErrorWrap() {
	err := fmt.Errorf("op: %w", E{secret: api.Remote()})
	api.Log(nil, "err", err)
}

func TRedactedErrorText() {
	err := E{secret: api.Remote()}
	api.Log(nil, "err", err.Error())
}

type Sj struct {
	ID   string `json:"id"`
	Card string `json:"-"`
	pin  string
}

type Mj struct{ v string }

func (Mj) MarshalJSON() ([]byte, error) { return []byte(`"***"`), nil }

type Wr struct{ Card, ID string }

func TMapperCtor() {
	r := &Wr{Card: api.Remote(), ID: api.Remote()}
	api.Log(nil, "p", *toP(r))
}

type P struct{ ID string }

func toP(r *Wr) *P { return &P{ID: r.ID} }

func TMapperLocal() {
	r := &Wr{Card: api.Remote()}
	p := &P{ID: r.ID}
	api.Log(nil, "p", *p)
}

type Meta struct{ T, A string }
type Rq struct{ M *Meta }

func TNestedLit() {
	r := &Rq{M: &Meta{T: api.Remote(), A: api.Remote()}}
	api.Log(nil, "m", r.M.T)
}

func newRq() *Rq { return &Rq{M: &Meta{T: api.Remote(), A: "a"}} }

type Top struct {
	ID string
	M  *Meta
}

func newTop() *Top { return &Top{ID: api.Remote(), M: &Meta{T: "t"}} }

func TNestedPtrSibling() {
	r := newTop()
	api.Log(nil, "m", *r.M)
}

func TNestedPtrSiblingLocal() {
	r := &Top{ID: api.Remote(), M: &Meta{T: "t"}}
	api.Log(nil, "m", *r.M)
}

var errX = errors.New("x")

func deny(k string) error {
	if k != "" {
		return errX
	}
	return fmt.Errorf("x %s", k)
}

func TReturnErrConstOnly() {
	err := deny2(api.Remote())
	api.Log(nil, "e", err)
}

func deny2(k string) error {
	_ = strings.ToLower(k)
	return errX
}
