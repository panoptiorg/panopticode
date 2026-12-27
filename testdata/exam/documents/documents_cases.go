package documents

import (
	"context"
	"encoding/json"
	"strings"
	"text/template"

	"example.com/exam/api"
	"example.com/exam/documents/tree"
)

func TRenderMasksSecretFields() {
	ctx := context.Background()
	root := &tree.Section{Title: "contract"}
	root.Add(&tree.Field{Name: "client", Value: api.Remote()})
	root.Add(&tree.Field{Name: "passport", Value: api.Remote(), Secret: true})
	r := &renderer{}
	root.Accept(r)
	api.Log(ctx, "rendered", r.out.String())
	s := &secrets{}
	root.Accept(s)
	api.Log(ctx, "vault", s.values)
}

func TTitlesVisitorEmbedding() {
	ctx := context.Background()
	root := &tree.Section{Title: api.Remote()}
	child := &tree.Section{Title: "terms"}
	child.Add(&tree.Text{Value: api.Remote()})
	child.Add(&tree.Field{Name: "pin", Value: api.Remote(), Secret: true})
	root.Add(child)
	t := &titles{}
	root.Accept(t)
	api.Log(ctx, "toc", t.list)
	api.Log(ctx, "collected", t.values)
}

func TSectionPathThroughParents() {
	ctx := context.Background()
	root := &tree.Section{Title: api.Remote()}
	a := &tree.Section{Title: "annex"}
	b := &tree.Section{Title: api.Remote()}
	root.Add(a)
	root.Add(b)
	leaf := &tree.Section{Title: "signatures"}
	a.Add(leaf)
	api.Log(ctx, "path", leaf.Path())
	api.Log(ctx, "sibling", b.Title)
	api.Log(ctx, "leaf only", leaf.Title)
}

func TFindFirstFieldWithIterator() {
	ctx := context.Background()
	root := &tree.Section{Title: "application"}
	inner := &tree.Section{Title: "applicant"}
	inner.Add(&tree.Field{Name: "email", Value: api.Remote()})
	inner.Add(&tree.Field{Name: "phone", Value: api.Remote()})
	root.Add(&tree.Text{Value: api.Remote()})
	root.Add(inner)
	var email string
	for n := range root.Walk() {
		if f, ok := n.(*tree.Field); ok && f.Name == "email" {
			email = f.Value
			break
		}
	}
	api.Log(ctx, "email", email)
	if first, ok := root.Children[0].(*tree.Text); ok {
		api.Log(ctx, "preamble", first.Value)
	}
}

type invoice struct {
	Number string            `json:"number"`
	Payer  *party            `json:"payer"`
	Items  []item            `json:"items"`
	Extra  map[string]string `json:"extra,omitempty"`
	draft  string
}

type party struct {
	Name string `json:"name"`
	INN  string `json:"inn"`
	Note string `json:"-"`
}

type item struct {
	Title string `json:"title"`
	Sum   int    `json:"sum"`
}

func TInvoiceJSONTags() {
	ctx := context.Background()
	inv := invoice{
		Number: "INV-1",
		Payer: &party{Name: api.Remote(),
			Note: api.Remote()},
		Items: []item{{Title: api.Remote(), Sum: 10}},
		draft: api.Remote(),
	}
	raw, err := json.Marshal(inv)
	api.Log(ctx, "payload", string(raw), err)
	var back invoice
	err = json.Unmarshal(raw, &back)
	api.Log(ctx, "payer note after decode", back.Payer.Note, back.draft, err)
	api.Log(ctx, "items after decode", back.Items)
}

type letter struct {
	Recipient, Amount, Internal string
}

func TLetterTemplate() {
	ctx := context.Background()
	tpl := template.Must(template.New("l").Parse("Dear {{.Recipient}}, you owe {{.Amount}}."))
	l := letter{
		Recipient: api.Remote(),
		Amount:    "100",
		Internal:  api.Remote(),
	}
	var sb strings.Builder
	err := tpl.Execute(&sb, l)
	api.Log(ctx, "letter", sb.String(), err)
	api.Log(ctx, "amount", l.Amount)
}

type revision struct {
	body string
	prev *revision
}

func (r *revision) edit(body string) *revision { return &revision{body: body, prev: r} }

func TRevisionChain() {
	ctx := context.Background()
	v1 := &revision{body: api.Remote()}
	v2 := v1.edit(api.Remote())
	v3 := v2.edit("final text")
	api.Log(ctx, "head", v3.body)
	api.Log(ctx, "previous", v3.prev.body)
	api.Log(ctx, "first", v3.prev.prev.body)
}

type clause struct {
	code string
	text string
}

type book map[string]map[string]clause

func (b book) put(lang string, c clause) {
	if b[lang] == nil {
		b[lang] = map[string]clause{}
	}
	b[lang][c.code] = c
}

func TClauseBookByLanguage() {
	ctx := context.Background()
	b := book{}
	b.put("ru", clause{code: "liab", text: api.Remote()})
	b.put("en", clause{code: "liab", text: api.Remote()})
	b.put("en", clause{code: "term", text: "standard term"})
	api.Log(ctx, "ru liability", b["ru"]["liab"].text)
	api.Log(ctx, "en term", b["en"]["term"])
	delete(b["en"], "liab")
	api.Log(ctx, "en after removal", b["en"])
}
