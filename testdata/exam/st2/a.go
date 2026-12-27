package st2

import (
	"example.com/exam/api"
	"fmt"
)

func T_precisionZero() {
	s := api.Remote()
	api.Log(nil, "zero", fmt.Sprintf("%.0s", s))
}

func T_indexVerb() {
	s := api.Remote()
	api.Log(nil, "second", fmt.Sprintf("%[2]s", s, "b"))
}

func T_typeVerb() {
	s := api.Remote()
	api.Log(nil, "type", fmt.Sprintf("%T", s))
}
