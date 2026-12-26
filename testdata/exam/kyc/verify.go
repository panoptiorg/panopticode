// Package kyc checks the identity of new customers.
package kyc

import (
	"bytes"
	"context"
	"encoding/json"
	"encoding/xml"
	"strings"

	"example.com/exam/api"
	"example.com/exam/kyc/dto"
	"example.com/exam/kyc/parse"
)

func TJSONAnswerToIdentity() {
	ctx := context.Background()
	raw, err := json.Marshal(dto.PersonJSON{
		FirstName: api.Remote(),
		LastName:  "Smith",
		Document:  dto.DocumentJSON{Number: api.Remote()},
		Internal:  api.Remote(),
	})
	if err != nil {
		return
	}
	id, err := parse.Person(raw)
	api.Log(ctx, "name", "full", id.Full)
	api.Log(ctx, "doc", "passport", id.Passport)
	api.Log(ctx, "issuer", "issuer", id.Issuer, "err", err)
}

func THiddenFieldNotOnWire() {
	ctx := context.Background()
	p := dto.PersonJSON{}
	p.Internal = api.Remote()
	p.Extra = map[string]string{"channel": api.Remote()}
	var buf bytes.Buffer
	if err := json.NewEncoder(&buf).Encode(p); err != nil {
		return
	}
	api.Log(ctx, "wire", "body", buf.String())
	api.Log(ctx, "struct", "person", p)
}

func TXMLVerdictMatches() {
	ctx := context.Background()
	alias := api.Remote()
	comment := api.Remote()
	out, err := xml.Marshal(dto.VerdictXML{
		Ref:     "r-1",
		Status:  "review",
		Comment: comment,
		Matches: []dto.Match{{List: "sanctions", Alias: alias}},
	})
	if err != nil {
		return
	}
	v, err := parse.Verdict(string(out))
	if err != nil {
		return
	}
	for _, m := range v.Matches {
		api.Log(ctx, "match", "list", m.List, "alias", m.Alias)
	}
	api.Log(ctx, "verdict", "status", v.Status, "ref", v.Ref)
	api.Log(ctx, "verdict", "comment", v.Comment)
}

type passportReply struct {
	Valid  bool   `json:"valid"`
	Holder string `json:"holder"`
	Code   int    `json:"code"`
}

func TGenericDecode() {
	ctx := context.Background()
	holder := api.Remote()
	raw, _ := json.Marshal(passportReply{Valid: true, Holder: holder, Code: 7})
	reply, err := parse.Decode[passportReply](raw)
	if err != nil {
		return
	}
	api.Log(ctx, "reply", "holder", reply.Holder)
	api.Log(ctx, "reply", "valid", reply.Valid, "code", reply.Code)
}

func TDynamicMapAnswer() {
	ctx := context.Background()
	phoneIn := api.Remote()
	emailIn := api.Remote()
	body := `{"status":"ok","subject":{"phone":"` + phoneIn + `","email":"` + emailIn + `"},"score":10}`
	var doc map[string]any
	if err := json.Unmarshal([]byte(body), &doc); err != nil {
		return
	}
	subject, ok := doc["subject"].(map[string]any)
	if !ok {
		return
	}
	phone, _ := subject["phone"].(string)
	api.Log(ctx, "subject", "phone", phone)
	api.Log(ctx, "status", "status", doc["status"], "score", doc["score"])
	delete(subject, "email")
	api.Log(ctx, "subject without email", "subject", subject)
}

type secretString string

func (secretString) MarshalJSON() ([]byte, error) { return []byte(`"***"`), nil }

type supportCase struct {
	Ticket string       `json:"ticket"`
	Selfie secretString `json:"selfie"`
	Note   string       `json:"note"`
}

func TSecretMarshaller() {
	ctx := context.Background()
	c := supportCase{Ticket: "T-1"}
	c.Selfie = secretString(api.Remote())
	c.Note = api.Remote()
	b, err := json.Marshal(c)
	if err != nil {
		return
	}
	api.Log(ctx, "case", "json", string(b))
	api.Log(ctx, "case", "ticket", c.Ticket)
}

type check interface {
	Run(subject string) (string, error)
}

type registry struct{ answer string }

func (r registry) Run(subject string) (string, error) {
	out, err := xml.Marshal(dto.VerdictXML{Ref: "reg", Status: r.answer})
	return string(out), err
}

type blacklist struct{}

func (blacklist) Run(subject string) (string, error) {
	var sb strings.Builder
	sb.WriteString(`<verdict ref="bl"><status>clear</status><comment>`)
	if err := xml.EscapeText(&sb, []byte(subject)); err != nil {
		return "", err
	}
	sb.WriteString(`</comment></verdict>`)
	return sb.String(), nil
}

func TChecksInSequence() {
	ctx := context.Background()
	subject := api.Remote()
	checks := []check{registry{answer: api.Remote()}, blacklist{}}
	verdicts := map[string]dto.VerdictXML{}
	for _, c := range checks {
		raw, err := c.Run(subject)
		if err != nil {
			continue
		}
		v, err := parse.Verdict(raw)
		if err != nil {
			continue
		}
		verdicts[v.Ref] = v
	}
	api.Log(ctx, "registry", "status", verdicts["reg"].Status)
	api.Log(ctx, "blacklist", "comment", verdicts["bl"].Comment)
	api.Log(ctx, "blacklist", "status", verdicts["bl"].Status)
}

type profile struct {
	Public  dto.PersonJSON
	Private string
}

func publicView(p *profile) dto.PersonJSON {
	v := p.Public
	v.Document = dto.DocumentJSON{Issuer: v.Document.Issuer}
	return v
}

func TPublicViewDropsNumber() {
	ctx := context.Background()
	p := &profile{Private: api.Remote()}
	p.Public.FirstName = api.Remote()
	p.Public.Document.Number = api.Remote()
	p.Public.Document.Issuer = api.Remote()
	view := publicView(p)
	out, _ := json.MarshalIndent(view, "", "  ")
	api.Log(ctx, "public", "view", string(out))
	api.Log(ctx, "stored", "number", p.Public.Document.Number)
}
