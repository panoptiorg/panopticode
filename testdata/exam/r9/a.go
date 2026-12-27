package r9

import (
	"encoding/json"

	"example.com/exam/api"
)

type Dto struct {
	ID   string `json:"id"`
	Pwd  string `json:"-"`
	note string
}

func TMarshalDash() {
	d := Dto{ID: "1"}
	d.Pwd = api.Remote()
	b, _ := json.Marshal(d)
	api.Log(nil, "b", string(b))
}

func TMarshalUnexported() {
	d := Dto{}
	d.note = api.Remote()
	b, _ := json.Marshal(d)
	api.Log(nil, "b", string(b))
}

type Mj struct{ v string }

func (Mj) MarshalJSON() ([]byte, error) { return []byte(`"***"`), nil }

func TMarshalCustom() {
	b, _ := json.Marshal(Mj{v: api.Remote()})
	api.Log(nil, "b", string(b))
}
