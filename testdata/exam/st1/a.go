package st1

import (
	"example.com/exam/api"
	"fmt"
)

type h struct{ secret string }

func (h) String() string { return "hidden" }

func T_printStringer() {
	v := h{secret: api.Remote()}
	api.Log(nil, "v", v)
}

func T_sprintfStringer() {
	v := h{secret: api.Remote()}
	api.Log(nil, "v", fmt.Sprintf("%s", v))
}

func T_callString() {
	v := h{secret: api.Remote()}
	api.Log(nil, "v", v.String())
}
