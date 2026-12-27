package mc4

import (
	"example.com/exam/api"
)

type box struct{ v string }

func T_ptrSliceRange() {
	b := &box{}
	js := []*box{b}
	for _, j := range js {
		j.v = api.Remote()
	}
	api.Log(nil, "s", b.v)
}
