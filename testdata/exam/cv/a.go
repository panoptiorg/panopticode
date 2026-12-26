package cv

import (
	"bytes"
	"encoding/json"
	"errors"
	"fmt"
	"maps"
	"slices"
	"strings"
	"text/template"

	"example.com/exam/api"
)

type PBUser struct {
	Name, Email *string
	Address     *PBAddress
	Tags        []string
}
type PBAddress struct{ City, Street string }

func (u *PBUser) GetName() string {
	if u != nil && u.Name != nil {
		return *u.Name
	}
	return ""
}
func (u *PBUser) GetEmail() string {
	if u != nil && u.Email != nil {
		return *u.Email
	}
	return ""
}
func (u *PBUser) GetAddress() *PBAddress {
	if u != nil {
		return u.Address
	}
	return nil
}
func (a *PBAddress) GetCity() string {
	if a != nil {
		return a.City
	}
	return ""
}

func ptr[T any](v T) *T { return &v }

func deref[T any](p *T) (v T) {
	if p != nil {
		v = *p
	}
	return
}

func TGetters() {
	u := &PBUser{Name: ptr(api.Remote()),
		Address: &PBAddress{City: api.Remote(),
			Street: api.Remote()}}
	api.Log(nil, "name", u.GetName())
	api.Log(nil, "email", u.GetEmail())
	api.Log(nil, "city", u.GetAddress().GetCity())
}

func TNilGetters() {
	var u *PBUser
	v := api.Remote()
	api.Log(nil, "city", u.GetAddress().GetCity()+u.GetName())
	api.Log(nil, "v", len(v))
}

func TPtrHelpers() {
	a, b := ptr(api.Remote()), ptr(api.Remote())
	api.Log(nil, "a", deref(a))
	_ = b
	var n *string
	api.Log(nil, "n", deref(n))
}

type Patch struct{ Name, Phone, Note *string }
type Profile struct{ Name, Phone, Note string }

func (p *Profile) Apply(x Patch) {
	if x.Name != nil {
		p.Name = *x.Name
	}
	if x.Phone != nil {
		p.Phone = *x.Phone
	}
	if x.Note != nil {
		p.Note = *x.Note
	}
}

func TPatch() {
	p := &Profile{Phone: api.Remote()}
	p.Apply(Patch{Name: ptr(api.Remote())})
	api.Log(nil, "name", p.Name)
	api.Log(nil, "phone", p.Phone)
	api.Log(nil, "note", p.Note)
}

func TPatchOverwrite() {
	p := &Profile{Phone: api.Remote()}
	p.Apply(Patch{Phone: ptr("hidden")})
	api.Log(nil, "phone", p.Phone)
}

type APIUser struct {
	Login, Password, Mail string
}
type DomainUser struct {
	Login, Hash, Mail string
}
type Row struct {
	Cols map[string]any
}

func toDomain(a APIUser) DomainUser {
	return DomainUser{Login: a.Login, Hash: fmt.Sprintf("%d", len(a.Password)), Mail: strings.ToLower(a.Mail)}
}
func toRow(d DomainUser) Row {
	return Row{Cols: map[string]any{"login": d.Login, "hash": d.Hash}}
}

func TConvert() {
	in := APIUser{
		Login:    api.Remote(),
		Password: api.Remote(),
		Mail:     "a@b",
	}
	d := toDomain(in)
	api.Log(nil, "d", d)
	api.Log(nil, "row", toRow(d).Cols["login"])
}

func mapSlice[A, B any](in []A, f func(A) B) []B {
	out := make([]B, 0, len(in))
	for _, v := range in {
		out = append(out, f(v))
	}
	return out
}

func TMapSlice() {
	in := []APIUser{{Login: api.Remote(), Password: api.Remote()}}
	logins := mapSlice(in, func(a APIUser) string { return a.Login })
	api.Log(nil, "logins", logins)
}

func TConvertStructConv() {
	type dto APIUser
	a := APIUser{Password: api.Remote()}
	d := dto(a)
	d.Password = ""
	api.Log(nil, "d", d)
	api.Log(nil, "a", a.Login)
}

func TCopyRedact() {
	a := APIUser{Login: api.Remote(),
		Password: api.Remote()}
	safe := a
	safe.Password = "***"
	api.Log(nil, "safe", safe)
}

func (a *APIUser) Sanitize() { a.Password = "" }

func TSanitizeMethod() {
	a := &APIUser{Login: api.Remote(),
		Password: api.Remote()}
	a.Sanitize()
	api.Log(nil, "a", *a)
}

func TSanitizeLoop() {
	us := []APIUser{{Password: api.Remote()}}
	for i := range us {
		us[i].Sanitize()
	}
	api.Log(nil, "us", us)
}

func (a APIUser) Redacted() APIUser {
	a.Password = "-"
	return a
}

func TRedactedCopy() {
	a := APIUser{Login: api.Remote(), Password: api.Remote()}
	api.Log(nil, "r", a.Redacted())
}

type Page struct {
	Items []string
	Next  string
}
type client struct{ pages map[string]Page }

func (c client) List(cur string) (Page, error) {
	p, ok := c.pages[cur]
	if !ok {
		return Page{}, errors.New("bad cursor " + cur)
	}
	return p, nil
}

func TPaginate() {
	c := client{pages: map[string]Page{
		"":   {Items: []string{api.Remote()}, Next: "p2"},
		"p2": {Items: []string{api.Remote()}},
	}}
	var all []string
	cur := ""
	for {
		p, err := c.List(cur)
		if err != nil {
			break
		}
		all = append(all, p.Items...)
		if p.Next == "" {
			break
		}
		cur = p.Next
	}
	api.Log(nil, "all", all)
}

func TPageError() {
	c := client{}
	cur := api.Remote()
	p, err := c.List(cur)
	api.Log(nil, "err", err)
	api.Log(nil, "p", p)
}

func TIterator() {
	seq := func(yield func(string, int) bool) {
		if !yield(api.Remote(), 1) {
			return
		}
		yield("z", 2)
	}
	for s, n := range seq {
		api.Log(nil, "s", s)
		api.Log(nil, "n", n)
	}
}

func TSortedKeys() {
	m := map[string]string{api.Remote(): "v",
		"k": api.Remote()}
	keys := slices.Sorted(maps.Keys(m))
	api.Log(nil, "keys", keys)
}

func TCloneMap() {
	m := map[string]string{"a": api.Remote()}
	c := maps.Clone(m)
	m["b"] = api.Remote()
	api.Log(nil, "c", c)
}

type BaseReq struct{ RequestID, Actor string }

func (b BaseReq) Meta() string       { return "rid=" + b.RequestID }
func (b *BaseReq) SetActor(a string) { b.Actor = a }

type CreateReq struct {
	BaseReq
	Title, Secret string
}
type metaer interface{ Meta() string }

func logMeta(m metaer) { api.Log(nil, "meta", m.Meta()) }

func TEmbeddedBase() {
	r := &CreateReq{BaseReq: BaseReq{RequestID: api.Remote()},
		Secret: api.Remote()}
	r.SetActor(api.Remote())
	logMeta(r)
	api.Log(nil, "actor", r.Actor)
	api.Log(nil, "base", r.BaseReq)
}

type Audit struct {
	Actor, Action string
	Before, After any
}
type auditor struct{ recs []Audit }

func (a *auditor) add(actor, action string, before, after any) {
	a.recs = append(a.recs, Audit{actor, action, before, after})
}

func TAudit() {
	a := &auditor{}
	old := Profile{Name: api.Remote()}
	upd := old
	upd.Name = "anon"
	a.add("sys", "rename", old.Note, upd)
	for _, r := range a.recs {
		api.Log(nil, "audit", r.After)
		api.Log(nil, "action", r.Action)
	}
}

func TTemplate() {
	t := template.Must(template.New("t").Parse("hello {{.Name}}"))
	var b bytes.Buffer
	if err := t.Execute(&b, Profile{Name: api.Remote()}); err != nil {
		return
	}
	api.Log(nil, "out", b.String())
}

func TReplacer() {
	tpl := "user {name} key {key}"
	out := strings.NewReplacer("{name}", api.Remote(), "{key}", "x").Replace(tpl)
	api.Log(nil, "out", out)
}

func render(tpl string, vars map[string]string) string {
	for k, v := range vars {
		tpl = strings.ReplaceAll(tpl, "$"+k, v)
	}
	return tpl
}

func TRender() {
	api.Log(nil, "o", render("hi $n", map[string]string{"n": api.Remote()}))
}

func TJSON() {
	type payload struct {
		Name string `json:"name"`
		Pass string `json:"-"`
	}
	b, _ := json.Marshal(payload{Name: api.Remote(),
		Pass: api.Remote()})
	api.Log(nil, "b", string(b))
}

func TJSONRoundTrip() {
	b, _ := json.Marshal(map[string]string{"login": api.Remote()})
	var u APIUser
	if err := json.Unmarshal(b, &u); err != nil {
		return
	}
	api.Log(nil, "login", u.Login)
}

type validator func(APIUser) error

func validate(u APIUser, vs ...validator) error {
	for _, v := range vs {
		if err := v(u); err != nil {
			return err
		}
	}
	return nil
}

func hasLogin(u APIUser) error {
	if u.Login == "" {
		return errors.New("no login")
	}
	return nil
}
func strongPass(u APIUser) error {
	if len(u.Password) < 100 {
		return fmt.Errorf("weak password for %s", u.Login)
	}
	return nil
}

func TValidators() {
	u := APIUser{Login: api.Remote(),
		Password: api.Remote()}
	err := validate(u, hasLogin, strongPass)
	api.Log(nil, "err", err)
}

type Sender interface{ Send(to, body string) error }
type spy struct {
	tos, bodies []string
}

func (s *spy) Send(to, body string) error {
	s.tos = append(s.tos, to)
	s.bodies = append(s.bodies, body)
	return nil
}

func welcome(s Sender, to, pass string) error { return s.Send(to, "pw "+pass) }

func TSpy() {
	s := &spy{}
	_ = welcome(s, api.Remote(), api.Remote())
	api.Log(nil, "to", s.tos)
}

type fake struct {
	SendFn func(string, string) error
}

func (f fake) Send(a, b string) error { return f.SendFn(a, b) }

func TFakeFn() {
	var got string
	f := fake{SendFn: func(to, body string) error { got = to; return nil }}
	_ = welcome(f, api.Remote(),
		api.Remote())
	api.Log(nil, "got", got)
}

func TDeepNil() {
	var rows []Row
	r := Row{Cols: map[string]any{"a": api.Remote()}}
	rows = append(rows, r)
	s, _ := rows[0].Cols["a"].(string)
	n, ok := rows[0].Cols["a"].(int)
	api.Log(nil, "s", s)
	api.Log(nil, "n", n, ok)
}

func TSlicesFunc() {
	us := []APIUser{{Login: "a", Mail: api.Remote()}, {Login: "b", Mail: api.Remote()}}
	i := slices.IndexFunc(us, func(u APIUser) bool { return u.Login == "b" })
	api.Log(nil, "found", us[i].Mail)
}

func TFilter() {
	in := []APIUser{{Login: "svc", Mail: api.Remote()}}
	out := slices.DeleteFunc(slices.Clone(in), func(u APIUser) bool { return u.Login == "svc" })
	api.Log(nil, "out", out)
}
