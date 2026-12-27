package cont

import (
	"slices"

	"example.com/exam/api"
)

type item struct{ id, secret string }

func T_mapOfStructs() {
	m := map[string]item{"a": {id: "1", secret: api.Remote()}}
	it := m["a"]
	it.id = api.Remote()
	api.Log(nil, "mapid", m["a"].id)
	api.Log(nil, "mapsec", m["a"].secret)
	api.Log(nil, "copyid", it.id)
}

func T_mapOfPointers() {
	m := map[string]*item{"a": {id: "1"}}
	it := m["a"]
	it.secret = api.Remote()
	api.Log(nil, "id", m["a"].id)
	api.Log(nil, "sec", m["a"].secret)
}

func T_mapDelete() {
	m := map[string]string{}
	m["k"] = api.Remote()
	delete(m, "k")
	api.Log(nil, "v", m["k"])
	api.Log(nil, "len", len(m))
}

func T_mapOverwriteKey() {
	m := map[string]string{"k": api.Remote()}
	m["k"] = "clean"
	api.Log(nil, "v", m["k"])
}

func T_mapTwoKeys() {
	m := map[string]string{}
	m["user"] = api.Remote()
	m["env"] = "prod"
	api.Log(nil, "env", m["env"])
	api.Log(nil, "user", m["user"])
}

func T_mapRangeKeys() {
	m := map[string]string{"host": api.Remote()}
	for k, v := range m {
		api.Log(nil, "k", k)
		api.Log(nil, "v", v)
	}
}

func T_sliceStructIndexWrite() {
	xs := []item{{id: "1"}, {id: "2"}}
	xs[1].secret = api.Remote()
	api.Log(nil, "s0", xs[0].secret)
	api.Log(nil, "s1", xs[1].secret)
	api.Log(nil, "id1", xs[1].id)
}

func T_rangeValueCopy() {
	xs := []item{{id: "1"}}
	for _, x := range xs {
		x.secret = api.Remote()
		api.Log(nil, "inloop", x.secret)
	}
	api.Log(nil, "after", xs[0].secret)
}

func T_rangeIndexWrite() {
	xs := []item{{id: "1"}}
	for i := range xs {
		xs[i].secret = api.Remote()
	}
	api.Log(nil, "sec", xs[0].secret)
	api.Log(nil, "id", xs[0].id)
}

func T_rangePointerElem() {
	xs := []*item{{id: "1"}}
	for _, x := range xs {
		x.secret = api.Remote()
	}
	api.Log(nil, "sec", xs[0].secret)
}

func T_indexAddr() {
	xs := []item{{id: "1"}}
	p := &xs[0]
	p.secret = api.Remote()
	api.Log(nil, "xs", xs)
}

func T_structCopy() {
	a := item{id: "1"}
	b := a
	b.secret = api.Remote()
	api.Log(nil, "a", a)
	api.Log(nil, "b", b)
}

func T_structPointerAlias() {
	a := &item{id: "1"}
	b := a
	b.secret = api.Remote()
	api.Log(nil, "a", *a)
}

func T_derefCopy() {
	a := &item{id: "1"}
	b := *a
	b.secret = api.Remote()
	api.Log(nil, "a", *a)
	api.Log(nil, "b", b)
}

func modVal(x item)  { x.secret = api.Remote() }
func modPtr(x *item) { x.secret = api.Remote() }

func T_passByValue() {
	a, b := item{}, item{}
	modVal(a)
	modPtr(&b)
	api.Log(nil, "a", a)
	api.Log(nil, "b", b)
}

func T_arrayCopy() {
	a := [3]string{"x", "y", "z"}
	b := a
	b[0] = api.Remote()
	api.Log(nil, "a", a)
	api.Log(nil, "b", b)
}

func setArr(a [2]string, v string) [2]string {
	a[0] = v
	return a
}

func T_arrayByValue() {
	var a [2]string
	b := setArr(a, api.Remote())
	api.Log(nil, "a", a)
	api.Log(nil, "b", b)
}

func setSl(s []string, v string) { s[0] = v }

func T_sliceShared() {
	a := []string{"x", "y"}
	setSl(a, api.Remote())
	api.Log(nil, "a", a)
}

func grow(s []string, v string) { s = append(s, v) }

func T_appendLost() {
	a := []string{"x"}
	grow(a, api.Remote())
	api.Log(nil, "a", a)
}

func T_appendReturned() {
	a := []string{"x"}
	b := append(a, api.Remote())
	api.Log(nil, "a", a)
	api.Log(nil, "b", b)
}

func T_subslice() {
	a := []string{api.Remote(), "b", "c"}
	tail := a[1:]
	head := a[:1]
	api.Log(nil, "tail", tail)
	api.Log(nil, "head", head)
}

func T_copyBuiltin() {
	src := []string{api.Remote()}
	dst := make([]string, 1)
	n := copy(dst, src)
	api.Log(nil, "dst", dst)
	api.Log(nil, "n", n)
}

func T_copyDirection() {
	src := []string{"clean"}
	dst := []string{api.Remote()}
	copy(dst, src)
	api.Log(nil, "src", src)
	api.Log(nil, "dst", dst)
}

func join(vs ...string) []string { return vs }

func T_variadic() {
	a := join("a", api.Remote())
	list := []string{api.Remote()}
	b := join(list...)
	c := join()
	api.Log(nil, "a", a)
	api.Log(nil, "b", b)
	api.Log(nil, "c", c)
}

func second(vs ...string) string { return vs[1] }

func T_variadicPick() {
	api.Log(nil, "s", second(api.Remote(), "two"))
}

func T_variadicMutate() {
	s := []string{"a"}
	setFirst(api.Remote(), s...)
	api.Log(nil, "s", s)
}

func setFirst(v string, xs ...string) { xs[0] = v }

func multi() (string, string, error) { return "host", api.Remote(), nil }

func T_multiResult() {
	h, p, err := multi()
	api.Log(nil, "h", h)
	api.Log(nil, "p", p)
	api.Log(nil, "err", err)
}

func T_swap() {
	a, b := api.Remote(), "clean"
	a, b = b, a
	api.Log(nil, "a", a)
	api.Log(nil, "b", b)
}

func T_shadow() {
	v := "outer"
	if true {
		v := api.Remote()
		api.Log(nil, "inner", v)
	}
	api.Log(nil, "outer", v)
}

func T_reassign() {
	v := api.Remote()
	api.Log(nil, "1", v)
	v = "clean"
	api.Log(nil, "2", v)
}

func T_fieldReassign() {
	x := &item{secret: api.Remote()}
	x.secret = ""
	api.Log(nil, "x", *x)
}

func T_labeledLoop() {
	out := "none"
	rows := [][]string{{"a", api.Remote()}}
outer:
	for _, r := range rows {
		for j, c := range r {
			if j == 0 {
				continue
			}
			out = c
			break outer
		}
	}
	api.Log(nil, "out", out)
}

const debug = false

func T_constFlag() {
	v := "x"
	if debug {
		v = api.Remote()
	}
	api.Log(nil, "v", v)
}

type kind int

const (
	kPublic kind = iota
	kPrivate
)

func pick(k kind, s string) string {
	switch k {
	case kPublic:
		return s
	case kPrivate:
		return "***"
	}
	return ""
}

func T_iotaSwitch() {
	a := pick(kPublic, api.Remote())
	b := pick(kPrivate, api.Remote())
	api.Log(nil, "a", a)
	api.Log(nil, "b", b)
}

func T_earlyReturn() {
	api.Log(nil, "v", early(true, api.Remote()))
}

func early(clean bool, s string) string {
	if clean {
		return "clean"
	}
	return s
}

func T_slicesDeleteInsert() {
	a := []string{"a", "b"}
	a = slices.Insert(a, 1, api.Remote())
	api.Log(nil, "a", a)
}

func T_clearMap() {
	m := map[string]string{"k": api.Remote()}
	clear(m)
	api.Log(nil, "m", m)
}

func T_sliceReset() {
	buf := []string{api.Remote()}
	buf = buf[:0]
	buf = append(buf, "x")
	api.Log(nil, "buf", buf)
}

func T_nestedMap() {
	m := map[string]map[string]string{}
	m["a"] = map[string]string{}
	m["b"] = map[string]string{}
	m["a"]["k"] = api.Remote()
	api.Log(nil, "a", m["a"])
	api.Log(nil, "b", m["b"])
}

func T_groupBy() {
	items := []item{{id: "1", secret: api.Remote()}}
	byID := map[string][]item{}
	for _, it := range items {
		byID[it.id] = append(byID[it.id], it)
	}
	for k := range byID {
		api.Log(nil, "key", k)
	}
	api.Log(nil, "grp", byID["1"])
}
