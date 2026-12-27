package documents

import (
	"bytes"
	"fmt"
	"strings"

	"example.com/exam/documents/tree"
)

type renderer struct {
	out   bytes.Buffer
	depth int
}

func (r *renderer) Text(t *tree.Text) { r.line(t.Value) }

func (r *renderer) Field(f *tree.Field) {
	v := f.Value
	if f.Secret {
		v = "***"
	}
	r.line(f.Name + "=" + v)
}

func (r *renderer) Enter(s *tree.Section) {
	r.line("# " + s.Title)
	r.depth++
}

func (r *renderer) Leave(*tree.Section) { r.depth-- }

func (r *renderer) line(s string) {
	fmt.Fprintf(&r.out, "%s%s\n", strings.Repeat("  ", r.depth), s)
}

type secrets struct{ values []string }

func (s *secrets) Text(*tree.Text) {}
func (s *secrets) Field(f *tree.Field) {
	if f.Secret {
		s.values = append(s.values, f.Value)
	}
}
func (s *secrets) Enter(*tree.Section) {}
func (s *secrets) Leave(*tree.Section) {}

type titles struct {
	secrets
	list []string
}

func (t *titles) Enter(s *tree.Section) { t.list = append(t.list, s.Title) }
