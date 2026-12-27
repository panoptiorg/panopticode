package red1

import (
	"errors"
	"fmt"
	"iter"
	"maps"
	"slices"
	"strings"

	"example.com/exam/api"
)

// arrays
func T_arrLit() {
	a := [2]string{api.Remote(), "y"}
	api.Log(nil, "a", a)
}
func T_arrWrite() {
	var a [2]string
	a[0] = api.Remote()
	api.Log(nil, "a", a)
}
func T_arrWriteElem() {
	var a [2]string
	a[0] = api.Remote()
	api.Log(nil, "a0", a[0])
}
func T_arrWriteSlice() {
	var a [2]string
	a[0] = api.Remote()
	api.Log(nil, "a", a[:])
}
func T_arrPtrWrite() {
	a := &[2]string{}
	a[0] = api.Remote()
	api.Log(nil, "a", *a)
}

type holder struct{ a [2]string }

func T_arrField() {
	var h holder
	h.a[0] = api.Remote()
	api.Log(nil, "h", h)
}
func T_arrAssignCopy() {
	var a [2]string
	a[0] = api.Remote()
	b := a
	api.Log(nil, "b", b)
}

// recover
func rcv1() {
	defer func() { api.Log(nil, "r", recover()) }()
	panic(api.Remote())
}
func T_recoverSameFunc() { rcv1() }
func thr(s string)       { panic(s) }
func rcv2() {
	defer func() { api.Log(nil, "r", recover()) }()
	thr(api.Remote())
}
func T_recoverCallee() { rcv2() }
func rcv3() (out any) {
	defer func() { out = recover() }()
	panic(api.Remote())
}
func T_recoverNamedDirect() { api.Log(nil, "r", rcv3()) }
func rcv4() (out any) {
	defer func() {
		if r := recover(); r != nil {
			out = r
		}
	}()
	panic(api.Remote())
}
func T_recoverNamedIf() { api.Log(nil, "r", rcv4()) }
func handleR() {
	if r := recover(); r != nil {
		api.Log(nil, "h", r)
	}
}
func rcv5() {
	defer handleR()
	panic(api.Remote())
}
func T_recoverHelper() { rcv5() }

// iterators
func own(x string) iter.Seq[string] {
	return func(yield func(string) bool) { yield(x) }
}
func T_iterOwn() {
	for v := range own(api.Remote()) {
		api.Log(nil, "v", v)
	}
}
func T_iterOwnAssignOuter() {
	o := ""
	for v := range own(api.Remote()) {
		o = v
	}
	api.Log(nil, "o", o)
}
func T_iterOwnBreak() {
	o := ""
	for v := range own(api.Remote()) {
		o = v
		break
	}
	api.Log(nil, "o", o)
}
func retIn() string {
	for v := range own(api.Remote()) {
		return v
	}
	return ""
}
func T_iterOwnReturn() { api.Log(nil, "r", retIn()) }
func T_slicesValues() {
	for v := range slices.Values([]string{api.Remote()}) {
		api.Log(nil, "v", v)
	}
}
func T_slicesAll() {
	for _, v := range slices.All([]string{api.Remote()}) {
		api.Log(nil, "v", v)
	}
}
func T_slicesBackward() {
	for _, v := range slices.Backward([]string{api.Remote()}) {
		api.Log(nil, "v", v)
	}
}
func T_mapsValues() {
	for v := range maps.Values(map[int]string{1: api.Remote()}) {
		api.Log(nil, "v", v)
	}
}
func T_mapsKeysRange() {
	for k := range maps.Keys(map[string]int{api.Remote(): 1}) {
		api.Log(nil, "k", k)
	}
}
func T_collectOwn() { api.Log(nil, "c", slices.Collect(own(api.Remote()))) }
func T_sortedOwn()  { api.Log(nil, "c", slices.Sorted(own(api.Remote()))) }
func T_collectValues() {
	api.Log(nil, "c", slices.Collect(slices.Values([]string{api.Remote()})))
}
func T_pullOwn() {
	next, stop := iter.Pull(own(api.Remote()))
	defer stop()
	v, _ := next()
	api.Log(nil, "v", v)
}
func T_splitSeqMin() {
	for p := range strings.SplitSeq(api.Remote(), ",") {
		api.Log(nil, "p", p)
	}
}
func T_fieldsSeq() {
	for p := range strings.FieldsSeq("a " + api.Remote()) {
		api.Log(nil, "p", p)
	}
}
func T_lines() {
	for p := range strings.Lines(api.Remote()) {
		api.Log(nil, "p", p)
	}
}
func T_appendSeq() {
	a := slices.AppendSeq([]string{"a"}, own(api.Remote()))
	api.Log(nil, "a", a)
}
func T_mapsCollect() {
	m := maps.Collect(maps.All(map[string]string{"k": api.Remote()}))
	api.Log(nil, "m", m)
}

// errors
type denied struct{ user, token string }

func (e denied) Error() string { return "denied " + e.user }
func T_errMsgDirect() {
	e := denied{user: "bob", token: api.Remote()}
	api.Log(nil, "msg", e.Error())
}
func T_errMsgIface() {
	var e error = denied{user: "bob", token: api.Remote()}
	api.Log(nil, "msg", e.Error())
}
func T_errPrint() {
	var e error = denied{user: "bob", token: api.Remote()}
	api.Log(nil, "e", e)
}
func T_errPrintConcrete() {
	e := &denied{user: "bob", token: api.Remote()}
	api.Log(nil, "e", e)
}

type plainS struct{ user, token string }

func (e plainS) String() string { return "s " + e.user }
func T_stringerSprintf() {
	e := plainS{user: "bob", token: api.Remote()}
	api.Log(nil, "e", fmt.Sprintf("%v", e))
}
func T_errorfOfErr() {
	var e error = denied{user: "bob", token: api.Remote()}
	w := fmt.Errorf("w: %w", e)
	api.Log(nil, "w", w.Error())
}
func T_recoverErrPanic() {
	func() {
		defer func() { api.Log(nil, "rec", recover()) }()
		panic(errors.New(api.Remote()))
	}()
}
