package q1

import (
	"bytes"
	"errors"
	"fmt"

	"example.com/exam/api"
)

type U struct{ N, T string }

func TTwoObjWholeAndField() {
	a := &U{N: api.Remote()}
	b := &U{N: api.Remote()}
	api.Log(nil, "a", *a)
	api.Log(nil, "b", *b)
}

func TTwoObjFieldOnly() {
	a := &U{N: api.Remote()}
	b := &U{N: api.Remote()}
	api.Log(nil, "a", a.N)
	api.Log(nil, "b", b.N)
}

func TTwoObjNonPtr() {
	a := U{N: api.Remote()}
	b := U{N: api.Remote()}
	api.Log(nil, "a", a)
	api.Log(nil, "b", b)
}

func TTwoObjAssign() {
	a := &U{}
	a.N = api.Remote()
	b := &U{}
	b.N = api.Remote()
	api.Log(nil, "a", *a)
	api.Log(nil, "b", *b)
}

func TOverwriteWhole() {
	u := &U{T: api.Remote()}
	u.T = "***"
	api.Log(nil, "u", *u)
}

func TOverwriteWholeAssign() {
	u := &U{}
	u.T = api.Remote()
	u.T = "***"
	api.Log(nil, "u", *u)
}

func TOverwriteFieldRead() {
	u := &U{T: api.Remote()}
	u.T = "***"
	api.Log(nil, "t", u.T)
}

func TOverwriteValueStruct() {
	u := U{T: api.Remote()}
	u.T = "***"
	api.Log(nil, "u", u)
}

func TCopyThenWrite() {
	a := U{}
	b := a
	a.N = api.Remote()
	api.Log(nil, "b", b)
}

func TCopyThenWriteCopy() {
	a := U{}
	b := a
	b.N = api.Remote()
	api.Log(nil, "a", a)
}

func TCopyFieldRead() {
	a := U{}
	b := a
	a.N = api.Remote()
	api.Log(nil, "bn", b.N)
}

func TArrCopyA() {
	a := [2]string{}
	b := a
	a[0] = api.Remote()
	api.Log(nil, "a", a)
	_ = b
}

func TArrNoCopy() {
	a := [2]string{}
	a[0] = api.Remote()
	api.Log(nil, "a", a)
}

func TArrNoCopyElem() {
	a := [2]string{}
	a[0] = api.Remote()
	api.Log(nil, "a0", a[0])
}

func TArrLit() {
	a := [2]string{api.Remote(), "x"}
	api.Log(nil, "a", a)
}

func TArrLoopIndex() {
	var a [4]string
	for i := range 2 {
		a[i] = api.Remote()
	}
	api.Log(nil, "a", a)
}

func TArrField() {
	type S struct{ a [2]string }
	s := &S{}
	s.a[1] = api.Remote()
	api.Log(nil, "s", *s)
}

func TArrSlice() {
	var a [2]string
	a[0] = api.Remote()
	api.Log(nil, "a[:]", a[:])
}

func TArrBytes() {
	var a [64]byte
	copy(a[:], api.Remote())
	api.Log(nil, "a", string(a[:]))
}

func TPanicValue() {
	defer func() {
		api.Log(nil, "rec", recover())
	}()
	panic(api.Remote())
}

func TPanicErr() {
	err := run1()
	api.Log(nil, "err", err)
}

func run1() (err error) {
	defer func() {
		if r := recover(); r != nil {
			err = fmt.Errorf("panic: %v", r)
		}
	}()
	boom(api.Remote())
	return nil
}

func boom(v string) { panic(errors.New(v)) }

func TOutParamTwo() {
	a, b := &U{}, &U{}
	fill(a, api.Remote())
	fill(b, api.Remote())
	api.Log(nil, "a", *a)
	api.Log(nil, "b", *b)
}

func fill(u *U, v string) { u.N = v }

func TOutParamField() {
	a, b := &U{}, &U{}
	fill(a, api.Remote())
	fill(b, api.Remote())
	api.Log(nil, "a", a.N)
	api.Log(nil, "b", b.N)
}

func mk(v string) *U { return &U{N: v} }

func TCtorTwo() {
	a := mk(api.Remote())
	b := mk(api.Remote())
	api.Log(nil, "a", *a)
	api.Log(nil, "b", *b)
}

func TCtorTwoField() {
	a := mk(api.Remote())
	b := mk(api.Remote())
	api.Log(nil, "a", a.N)
	api.Log(nil, "b", b.N)
}

func TElemOverwriteRead() {
	s := []string{api.Remote()}
	s[0] = "***"
	api.Log(nil, "s0", s[0])
}

func TMapOverwriteRead() {
	m := map[string]string{}
	m["pw"] = api.Remote()
	m["pw"] = "***"
	api.Log(nil, "pw", m["pw"])
}

func TBufResetOnly() {
	var buf bytes.Buffer
	buf.WriteString(api.Remote())
	buf.Reset()
	api.Log(nil, "s", buf.String())
}

func TGlobalOverwriteLocal() {
	v := api.Remote()
	g = v
	g = "idle"
	api.Log(nil, "g", g)
}

var g string

func TFieldStateOverwrite() {
	s := &U{}
	s.N = api.Remote()
	reset(s)
	api.Log(nil, "s", s.N)
}

func reset(u *U) { u.N = "done" }

func TClosureReadBeforeWrite() {
	v := "a"
	f := func() { api.Log(nil, "v", v) }
	f()
	v = api.Remote()
	_ = v
}

func TPtrReadBeforeWrite() {
	u := &U{}
	show(u)
	u.N = api.Remote()
}

func show(u *U) { api.Log(nil, "show", u.N) }

func TDeferredLit() {
	v := "start"
	defer func() {}()
	api.Log(nil, "body", v)
	v = api.Remote()
}

func TDeferReadBeforeWrite() {
	v := "start"
	func() {
		defer func() { _ = v }()
		api.Log(nil, "body", v)
		v = api.Remote()
	}()
}

func TNamedDefer() { api.Log(nil, "n", named()) }

func named() (out string) {
	defer func() { out = "x" }()
	out = api.Remote()
	return
}
