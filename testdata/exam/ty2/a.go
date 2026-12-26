package ty2

import (
	"example.com/exam/api"
	"sort"
	"strings"
)

type byLen []string

func (b byLen) Len() int           { return len(b) }
func (b byLen) Less(i, j int) bool { return len(b[i]) < len(b[j]) }
func (b byLen) Swap(i, j int)      { b[i], b[j] = b[j], b[i] }

func T_sortConvert() {
	xs := []string{api.Remote()}
	sort.Sort(byLen(xs))
	api.Log(nil, "xs", xs)
}

func (b byLen) join() string { return strings.Join(b, ",") }

func T_convertThenMethod() {
	xs := []string{api.Remote()}
	api.Log(nil, "j", byLen(xs).join())
}

func T_convertThenJoin() {
	xs := byLen{api.Remote()}
	api.Log(nil, "j", strings.Join(xs, ","))
}

func T_convertLog() {
	xs := []string{api.Remote()}
	api.Log(nil, "j", byLen(xs))
}

func T_stringSliceSort() {
	xs := sort.StringSlice{api.Remote()}
	xs.Sort()
	api.Log(nil, "xs", []string(xs))
}

type labels map[string]string

func (l labels) set(v string) { l["k"] = v }

func T_namedMapMethod() {
	m := map[string]string{}
	labels(m).set(api.Remote())
	api.Log(nil, "m", m)
}

type fields struct{ Name string }
type row fields

func T_rowConv() {
	f := fields{Name: api.Remote()}
	r := row(f)
	api.Log(nil, "r", r)
}
