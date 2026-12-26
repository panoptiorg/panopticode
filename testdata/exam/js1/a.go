package js1

import (
	"encoding/json"
	"example.com/exam/api"
)

type p struct {
	Name   string
	Secret string `json:"-"`
}

func T_jsonDash() {
	data, _ := json.Marshal(p{Name: "n", Secret: api.Remote()})
	api.Log(nil, "data", string(data))
}

type q struct {
	Name   string
	secret string
}

func T_jsonUnexported() {
	data, _ := json.Marshal(q{Name: "n", secret: api.Remote()})
	api.Log(nil, "data", string(data))
}

type a1 struct{ ID, Token string }
type a2 struct{ ID string }

func T_jsonNarrow() {
	data, _ := json.Marshal(a1{ID: "7", Token: api.Remote()})
	var out a2
	json.Unmarshal(data, &out)
	api.Log(nil, "out", out)
}

func T_jsonSameTypeFields() {
	data, _ := json.Marshal(a1{ID: "7", Token: api.Remote()})
	var out a1
	json.Unmarshal(data, &out)
	api.Log(nil, "id", out.ID)
}

type s string

func (s) MarshalJSON() ([]byte, error) { return []byte(`"*"`), nil }

type c struct{ P s }

func T_jsonCustom() {
	data, _ := json.Marshal(c{P: s(api.Remote())})
	api.Log(nil, "data", string(data))
}
