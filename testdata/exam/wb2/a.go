package wb2

import (
	"example.com/exam/api"
)

type coll struct{ s string }
type h struct{ w *coll }

func (c *coll) put(s string) { c.s = s }

func T_ownFieldAliasLocalVar() {
	var c coll
	x := h{w: &c}
	x.w.put(api.Remote())
	api.Log(nil, "s", c.s)
}

type m struct{ p *string }

func T_ptrFieldToLocal() {
	var s string
	x := m{p: &s}
	*x.p = api.Remote()
	api.Log(nil, "s", s)
}
