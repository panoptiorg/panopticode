package u4

import (
	"bytes"
	"encoding/json"
	"net/http"
	"net/http/httptest"

	"example.com/exam/api"
)

func enc(v any) string {
	var b bytes.Buffer
	e := json.NewEncoder(&b)
	e.SetEscapeHTML(false)
	_ = e.Encode(v)
	return b.String()
}

type Dto struct {
	ID   string `json:"id"`
	Pwd  string `json:"-"`
	note string
}

func TJSONDash() {
	d := Dto{ID: "1"}
	d.Pwd = api.Remote()
	api.Log(nil, "b", enc(d))
}

func TJSONUnexported() {
	d := Dto{}
	d.note = api.Remote()
	api.Log(nil, "b", enc(d))
}

func TJSONBoth() {
	d := Dto{}
	d.ID = api.Remote()
	d.Pwd = api.Remote()
	api.Log(nil, "b", enc(d))
}

func TJSONRoundTrip() {
	d := Dto{}
	d.ID = api.Remote()
	d.Pwd = api.Remote()
	var out Dto
	_ = json.Unmarshal([]byte(enc(d)), &out)
	api.Log(nil, "pwd", out.Pwd)
	api.Log(nil, "id", out.ID)
}

type Mj struct{ v string }

func (Mj) MarshalJSON() ([]byte, error) { return []byte(`"***"`), nil }

func TJSONCustom() {
	m := Mj{v: api.Remote()}
	api.Log(nil, "b", enc(m))
}

// ServeHTTP
type srv struct{}

func (srv) ServeHTTP(w http.ResponseWriter, r *http.Request) { api.Log(nil, "s", r.Header.Get("V")) }

func newReq() *http.Request {
	req := httptest.NewRequest("GET", "/a", nil)
	req.Header.Set("V", api.Remote())
	return req
}

func TServeOwnType() { srv{}.ServeHTTP(nil, newReq()) }

type other struct{}

func (other) Handle(w http.ResponseWriter, r *http.Request) { api.Log(nil, "o", r.Header.Get("V")) }

func TServeOtherName() { other{}.Handle(nil, newReq()) }

func TClosureHandlerCall() {
	h := func(w http.ResponseWriter, r *http.Request) { api.Log(nil, "c", r.Header.Get("V")) }
	h(nil, newReq())
}

func TClosureHandlerServe() {
	h := http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) { api.Log(nil, "cs", r.Header.Get("V")) })
	h.ServeHTTP(nil, newReq())
}

type Ev struct{ V string }

type proc struct{}

func (proc) ServeHTTP(w http.ResponseWriter, v string) { api.Log(nil, "p", v) }

func TServeNameOtherSig() { proc{}.ServeHTTP(nil, api.Remote()) }

// value struct cell
type U struct{ N, T string }

func TCopyThenWrite() {
	a := U{}
	b := a
	a.N = api.Remote()
	api.Log(nil, "b", b)
}

func TPassThenWrite() {
	a := U{}
	keep := snap(a)
	a.N = api.Remote()
	api.Log(nil, "keep", keep)
}
func snap(u U) U { return u }

func TOverwriteValue() {
	u := U{}
	u.N = api.Remote()
	u.N = "***"
	api.Log(nil, "u", u)
}

func TMaskValueReturned() {
	u := U{}
	u.N = api.Remote()
	u = masked(u)
	api.Log(nil, "u", u)
}
func masked(u U) U { u.N = "***"; return u }

func TMaskArgCopy() {
	u := U{}
	u.N = api.Remote()
	api.Log(nil, "u", masked(u))
}

func TMaskArgLit() {
	api.Log(nil, "u", masked(U{N: api.Remote()}))
}

func TMapValueCopy() {
	m := map[string]U{}
	u := U{}
	m["k"] = u
	u.N = api.Remote()
	api.Log(nil, "m", m)
}

func TRangeValueCopy() {
	us := []U{{}}
	for _, u := range us {
		u.N = api.Remote()
		_ = u
	}
	api.Log(nil, "us", us)
}

func mask(u *U) { u.N = "***" }

func TPtrMaskHelper() {
	u := &U{}
	u.N = api.Remote()
	mask(u)
	api.Log(nil, "u", *u)
}

func TValMaskHelper() {
	var u U
	u.N = api.Remote()
	mask(&u)
	api.Log(nil, "n", u.N)
}

func TDefaultFill() {
	u := U{N: "keep"}
	fill(&u, api.Remote())
	api.Log(nil, "u", u)
}

func fill(u *U, def string) {
	if u.N == "" {
		u.N = def
	}
}
