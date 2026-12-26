// Package render turns invoices into text documents.
package render

import (
	"bytes"
	"fmt"
	"io"
	"strings"
	"text/template"

	"example.com/exam/billing/invoice"
)

type Renderer interface {
	Render(w io.Writer, inv invoice.Invoice) error
}

type Plain struct{}

func (Plain) Render(w io.Writer, inv invoice.Invoice) error {
	_, err := fmt.Fprintf(w, "invoice %s for %s, total %d", inv.Number, inv.Buyer.Name, inv.Total())
	return err
}

type Templated struct {
	tmpl *template.Template
}

func NewTemplated(text string) Templated {
	return Templated{tmpl: template.Must(template.New("invoice").Parse(text))}
}

func (t Templated) Render(w io.Writer, inv invoice.Invoice) error {
	return t.tmpl.Execute(w, inv)
}

// Footer adds a footer after what the wrapped renderer writes.
type Footer struct {
	Next Renderer
	Text string
}

func (f Footer) Render(w io.Writer, inv invoice.Invoice) error {
	if err := f.Next.Render(w, inv); err != nil {
		return fmt.Errorf("footer: %w", err)
	}
	_, err := io.WriteString(w, " | "+f.Text)
	return err
}

func String(r Renderer, inv invoice.Invoice) (string, error) {
	var buf bytes.Buffer
	if err := r.Render(&buf, inv); err != nil {
		return "", err
	}
	return buf.String(), nil
}

func Table(lines []invoice.Line) string {
	var sb strings.Builder
	for n, l := range lines {
		fmt.Fprintf(&sb, "%d. %s x%d = %d\n", n+1, l.Title, l.Qty, l.Price*l.Qty)
	}
	return sb.String()
}
