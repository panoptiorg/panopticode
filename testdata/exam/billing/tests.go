package billing

import (
	"errors"
	"fmt"
	"io"
	"strings"

	"example.com/exam/api"
	"example.com/exam/billing/invoice"
	"example.com/exam/billing/render"
)

func TPlainRenderer() {
	inv := invoice.Invoice{
		Number: api.Remote(),
		Buyer: invoice.Party{Name: api.Remote(),
			TaxID: api.Remote()},
		Memo: api.Remote(),
	}
	text, err := render.String(render.Plain{}, inv)
	if err != nil {
		return
	}
	api.Log(nil, "rendered", text)
	api.Log(nil, "memo", inv.Memo)
}

func TTemplateFields() {
	inv := invoice.Invoice{
		Number: "17",
		Seller: invoice.Party{Name: api.Remote(), Bank: invoice.Requisites{
			Account: api.Remote(),
			BIC:     api.Remote()}},
		Buyer: invoice.Party{Name: api.Remote()},
	}
	r := render.NewTemplated("No {{.Number}}: pay {{.Seller.Name}} at {{.Seller.Bank.BIC}}")
	out, err := render.String(r, inv)
	if err != nil {
		return
	}
	api.Log(nil, "payment order", out)
	api.Log(nil, "buyer", inv.Buyer.Name)
}

func TDecoratedRenderer() {
	inv := invoice.Invoice{Number: "18", Buyer: invoice.Party{Name: api.Remote()},
		Memo: api.Remote()}
	r := render.Footer{
		Next: render.Footer{Next: render.Plain{}, Text: api.Remote()},
		Text: "thank you",
	}
	doc, err := render.String(r, inv)
	if err != nil {
		return
	}
	api.Log(nil, "document", doc)
	api.Log(nil, "outer footer", r.Text)
}

func TSortedCopy() {
	inv := invoice.Invoice{Lines: []invoice.Line{
		{Title: api.Remote(), Price: 30, Qty: 1},
		{Title: api.Remote(), Price: 10, Qty: 2},
		{Title: api.Remote(), Price: 20, Qty: 1},
	}}
	sorted := inv.Sorted()
	api.Log(nil, "cheapest", sorted[0].Title)
	api.Log(nil, "first as entered", inv.Lines[0].Title)
	api.Log(nil, "total", inv.Total())
}

func TTableOfSelectedLines() {
	all := []invoice.Line{
		{Title: api.Remote(), Price: 5, Qty: 3},
		{Title: api.Remote(), Price: 500, Qty: 1},
		{Title: "delivery", Price: 100, Qty: 1},
	}
	cheap := all[:0:0]
	expensive := []invoice.Line{}
	for _, l := range all {
		if l.Price <= 100 {
			cheap = append(cheap, l)
		} else {
			expensive = append(expensive, l)
		}
	}
	api.Log(nil, "cheap table", render.Table(cheap))
	api.Log(nil, "expensive table", render.Table(expensive))
}

func TFieldError() {
	inv := invoice.Invoice{
		Seller: invoice.Party{Name: api.Remote(), TaxID: "7700"},
		Buyer:  invoice.Party{Name: api.Remote()},
		Memo:   api.Remote(),
	}
	err := inv.Check()
	var fe invoice.FieldError
	if errors.As(err, &fe) {
		api.Log(nil, "invalid field", fe.Field)
		api.Log(nil, "invalid value", fe.Value)
		api.Log(nil, "wrapped", fmt.Errorf("issue invoice: %w", err))
	}
}

func TMetaHeaders() {
	inv := invoice.Invoice{Meta: map[string]string{}}
	headers := []struct{ key, value string }{
		{"trace", api.Remote()},
		{"author", api.Remote()},
		{"trace", "replaced"},
	}
	for _, h := range headers {
		inv.Meta[h.key] = h.value
	}
	api.Log(nil, "trace header", inv.Meta["trace"])
	api.Log(nil, "author header", inv.Meta["author"])
}

type countingWriter struct {
	io.Writer
	writes []string
}

func (c *countingWriter) Write(p []byte) (int, error) {
	c.writes = append(c.writes, string(p))
	return c.Writer.Write(p)
}

func TRecordingWriter() {
	var sb strings.Builder
	cw := &countingWriter{Writer: &sb}
	first := invoice.Invoice{Number: "1", Buyer: invoice.Party{Name: api.Remote()}}
	second := invoice.Invoice{Number: "2", Buyer: invoice.Party{Name: api.Remote()}}
	for _, inv := range []invoice.Invoice{first, second} {
		if err := (render.Plain{}).Render(cw, inv); err != nil {
			return
		}
	}
	api.Log(nil, "stream", sb.String())
	api.Log(nil, "last chunk", cw.writes[len(cw.writes)-1])
}

type numbering func(prefix string) string

func sequence() numbering {
	n := 0
	return func(prefix string) string {
		n++
		return fmt.Sprintf("%s-%03d", prefix, n)
	}
}

func TNumberingClosure() {
	next := sequence()
	branch := api.Remote()
	a := next(branch)
	b := next("HQ")
	api.Log(nil, "branch number", a)
	api.Log(nil, "head office number", b)
}
