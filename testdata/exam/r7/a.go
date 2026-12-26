package r7

import "example.com/exam/api"

type p struct{ tasks chan func() }

func (x p) runOne() { (<-x.tasks)() }

func TFuncChanFieldMethod() {
	x := p{make(chan func(), 1)}
	v := api.Remote()
	x.tasks <- func() { api.Log(nil, "v", v) }
	x.runOne()
}

func newP() *p {
	x := &p{make(chan func(), 1)}
	return x
}
func TFuncChanFieldCtor() {
	x := newP()
	v := api.Remote()
	x.tasks <- func() { api.Log(nil, "v", v) }
	(<-x.tasks)()
}

type s struct{ c chan string }

func TStructThroughChanRead() {
	q := make(chan s, 1)
	out := make(chan string, 1)
	out <- api.Remote()
	q <- s{out}
	api.Log(nil, "v", <-(<-q).c)
}
func TStructThroughChanWrite() {
	q := make(chan s, 1)
	out := make(chan string, 1)
	q <- s{out}
	(<-q).c <- api.Remote()
	api.Log(nil, "v", <-out)
}
func TPtrThroughChanWrite() {
	q := make(chan *struct{ v string }, 1)
	x := &struct{ v string }{}
	q <- x
	(<-q).v = api.Remote()
	api.Log(nil, "v", x.v)
}
func TPtrThroughSliceWrite() {
	x := &struct{ v string }{}
	l := []*struct{ v string }{x}
	l[0].v = api.Remote()
	api.Log(nil, "v", x.v)
}
