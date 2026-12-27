package errs

import (
	"errors"
	"fmt"
	"io"
	"iter"
	"maps"
	"slices"
	"strings"

	"example.com/exam/api"
)

type NotFound struct{ Key string }

func (e *NotFound) Error() string { return "not found: " + e.Key }

type Denied struct{ User, Token string }

func (e Denied) Error() string { return "denied " + e.User }

var ErrBase = errors.New("base")

func T_ownError() {
	var err error = &NotFound{Key: api.Remote()}
	api.Log(nil, "err", err)
	api.Log(nil, "msg", err.Error())
}

func T_errorHidesField() {
	var err error = Denied{User: "bob", Token: api.Remote()}
	api.Log(nil, "err", err)
	api.Log(nil, "msg", err.Error())
}

func T_wrapW() {
	err := fmt.Errorf("load %s: %w", api.Remote(), ErrBase)
	api.Log(nil, "full", err.Error())
	api.Log(nil, "cause", errors.Unwrap(err).Error())
	api.Log(nil, "is", errors.Is(err, ErrBase))
}

func find(k string) error { return fmt.Errorf("find: %w", &NotFound{Key: k}) }

func T_errorsAs() {
	err := find(api.Remote())
	var nf *NotFound
	if errors.As(err, &nf) {
		api.Log(nil, "key", nf.Key)
	}
	var d Denied
	if errors.As(err, &d) {
		api.Log(nil, "d", d.Token)
	}
}

func T_errorsAsType() {
	err := fmt.Errorf("x: %w", Denied{User: "u", Token: api.Remote()})
	if d, ok := errors.AsType[Denied](err); ok {
		api.Log(nil, "tok", d.Token)
		api.Log(nil, "user", d.User)
	}
}

func T_errorsJoin() {
	a := errors.New(api.Remote())
	b := errors.New("other")
	j := errors.Join(a, b)
	api.Log(nil, "j", j.Error())
	api.Log(nil, "b", b.Error())
}

type wrapped struct {
	op  string
	err error
}

func (w *wrapped) Error() string { return w.op + ": " + w.err.Error() }
func (w *wrapped) Unwrap() error { return w.err }

func T_customWrap() {
	inner := errors.New(api.Remote())
	var err error = &wrapped{op: "read", err: inner}
	api.Log(nil, "all", err.Error())
	api.Log(nil, "inner", errors.Unwrap(err).Error())
	var w *wrapped
	if errors.As(err, &w) {
		api.Log(nil, "op", w.op)
	}
}

func T_errorIsSentinel() {
	err := fmt.Errorf("%s: %w", api.Remote(), io.EOF)
	if errors.Is(err, io.EOF) {
		api.Log(nil, "eof", io.EOF.Error())
	}
}

func check(v string, fail bool) (string, error) {
	if fail {
		return "", errors.New("bad input " + v)
	}
	return v, nil
}

func T_errOrValue() {
	v, err := check(api.Remote(), true)
	api.Log(nil, "v", v)
	api.Log(nil, "err", err)
	w, err2 := check(api.Remote(), false)
	api.Log(nil, "w", w)
	api.Log(nil, "err2", err2)
}

func T_errReassign() {
	err := errors.New(api.Remote())
	err = errors.New("clean")
	api.Log(nil, "err", err)
}

type multiErr []error

func (m multiErr) Error() string {
	var s []string
	for _, e := range m {
		s = append(s, e.Error())
	}
	return strings.Join(s, ";")
}

func T_multiErr() {
	var m multiErr
	m = append(m, errors.New("one"))
	m = append(m, errors.New(api.Remote()))
	api.Log(nil, "m", m.Error())
}

func T_panicError() {
	func() {
		defer func() {
			r := recover()
			if err, ok := r.(error); ok {
				api.Log(nil, "rec", err.Error())
			}
		}()
		panic(fmt.Errorf("boom %s", api.Remote()))
	}()
}

func all(xs []string) iter.Seq[string] {
	return func(yield func(string) bool) {
		for _, x := range xs {
			if !yield(x) {
				return
			}
		}
	}
}

func T_rangeFunc() {
	var got []string
	for v := range all([]string{api.Remote(), "z"}) {
		got = append(got, v)
	}
	api.Log(nil, "got", got)
}

func pairs(k, v string) iter.Seq2[string, string] {
	return func(yield func(string, string) bool) { yield(k, v) }
}

func T_rangeFunc2() {
	for k, v := range pairs("key", api.Remote()) {
		api.Log(nil, "k", k)
		api.Log(nil, "v", v)
	}
}

func T_rangeFuncCollect() {
	got := slices.Collect(all([]string{api.Remote()}))
	api.Log(nil, "got", got)
}

func T_rangeFuncBreak() {
	out := ""
	for v := range slices.Values([]string{api.Remote()}) {
		out = v
		break
	}
	api.Log(nil, "out", out)
}

func T_rangeFuncReturn() {
	api.Log(nil, "r", firstOf(all([]string{api.Remote()})))
}

func firstOf(s iter.Seq[string]) string {
	for v := range s {
		return v
	}
	return ""
}

type set struct{ m map[string]string }

func (s set) All() iter.Seq2[string, string] { return maps.All(s.m) }

func T_mapsAll() {
	s := set{m: map[string]string{"k": api.Remote()}}
	for k, v := range s.All() {
		api.Log(nil, "k", k)
		api.Log(nil, "v", v)
	}
}

func T_iterPipeline() {
	up := func(in iter.Seq[string]) iter.Seq[string] {
		return func(yield func(string) bool) {
			for v := range in {
				if !yield("u:" + v) {
					return
				}
			}
		}
	}
	for v := range up(all([]string{api.Remote()})) {
		api.Log(nil, "v", v)
	}
}

func T_iterPull() {
	next, stop := iter.Pull(all([]string{api.Remote()}))
	defer stop()
	v, ok := next()
	api.Log(nil, "v", v, ok)
}

func T_splitSeq() {
	for p := range strings.SplitSeq("a,"+api.Remote(), ",") {
		api.Log(nil, "p", p)
	}
}

func T_rangeInt() {
	s := api.Remote()
	for i := range 2 {
		api.Log(nil, "i", i)
	}
	api.Log(nil, "s", s)
}

type errBox struct{ errs []error }

func (b *errBox) add(e error) {
	if e != nil {
		b.errs = append(b.errs, e)
	}
}

func T_errBox() {
	var a, b errBox
	a.add(errors.New(api.Remote()))
	b.add(errors.New("clean"))
	a.add(nil)
	api.Log(nil, "a", errors.Join(a.errs...))
	api.Log(nil, "b", errors.Join(b.errs...))
}
