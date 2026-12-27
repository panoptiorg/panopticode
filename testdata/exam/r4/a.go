package r4

import "example.com/exam/api"

func put(out chan<- string)        { out <- api.Remote() }
func take(in <-chan string) string { return <-in }
func drain(in <-chan string) {
	for s := range in {
		api.Log(nil, "d", s)
	}
}

func TSendOnlyParam() {
	c := make(chan string, 1)
	put(c)
	api.Log(nil, "v", <-c)
}
func TRecvOnlyParam() {
	c := make(chan string, 1)
	c <- api.Remote()
	api.Log(nil, "v", take(c))
}
func TRecvOnlyRange() {
	c := make(chan string, 1)
	c <- api.Remote()
	close(c)
	drain(c)
}
func TLocalConvert() {
	c := make(chan string, 1)
	var s chan<- string = c
	s <- api.Remote()
	api.Log(nil, "v", <-c)
}
func gen() <-chan string {
	c := make(chan string, 1)
	c <- api.Remote()
	return c
}
func TRecvOnlyReturn() { api.Log(nil, "v", <-gen()) }

type holder struct{ out chan<- string }

func TDirectionalField() {
	c := make(chan string, 1)
	h := holder{out: c}
	h.out <- api.Remote()
	api.Log(nil, "v", <-c)
}

// arrays
func TArrayIndexVar() {
	var a [3]string
	for i := range a {
		a[i] = api.Remote()
	}
	api.Log(nil, "a", a)
}
func TArrayWhole() {
	a := [1]string{api.Remote()}
	api.Log(nil, "a", a)
}
func TArrayRange() {
	a := [...]string{api.Remote()}
	for _, v := range a {
		api.Log(nil, "a", v)
	}
}
func TArraySlice() {
	a := [1]string{api.Remote()}
	api.Log(nil, "a", a[:])
}

type rec struct{ ids [2]string }

func TArrayField() {
	var r rec
	r.ids[0] = api.Remote()
	api.Log(nil, "a", r.ids[0])
}
func TArrayPtr() {
	a := &[1]string{}
	a[0] = api.Remote()
	api.Log(nil, "a", a[0])
}
func pair() [2]string { return [2]string{api.Remote(), "x"} }
func TArrayReturn() {
	p := pair()
	api.Log(nil, "a", p[0])
}
func TArrayMapKey() {
	m := map[[2]string]int{{api.Remote(), "x"}: 1}
	for k := range m {
		api.Log(nil, "k", k[0])
	}
}
