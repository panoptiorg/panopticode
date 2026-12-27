package mc3

import (
	"example.com/exam/api"
)

type box struct{ v string }
type w struct{ b *box }

func T_sliceDirect() {
	b := &box{}
	js := []w{{b: b}}
	js[0].b.v = api.Remote()
	api.Log(nil, "s", b.v)
}
