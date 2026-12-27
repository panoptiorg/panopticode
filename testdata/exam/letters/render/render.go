// Package render fills letter templates.
package render

import (
	"regexp"
	"strings"
	"text/template"
)

type Letter struct {
	Subject string
	Body    string
}

func Execute(tpl string, data any) (string, error) {
	t, err := template.New("letter").Funcs(template.FuncMap{
		"upper": strings.ToUpper,
		"hide":  func(string) string { return "•••" },
	}).Parse(tpl)
	if err != nil {
		return "", err
	}
	var sb strings.Builder
	if err := t.Execute(&sb, data); err != nil {
		return "", err
	}
	return sb.String(), nil
}

var holder = regexp.MustCompile(`\{(\w+)\}`)

// Fill replaces {name} holders with values; unknown holders stay.
func Fill(tpl string, vals map[string]string) string {
	return holder.ReplaceAllStringFunc(tpl, func(m string) string {
		if v, ok := vals[strings.Trim(m, "{}")]; ok {
			return v
		}
		return m
	})
}

type Option func(*Letter)

func WithSubject(s string) Option { return func(l *Letter) { l.Subject = s } }

func WithSignature(s string) Option {
	return func(l *Letter) { l.Body += "\n-- " + s }
}

func New(body string, opts ...Option) Letter {
	l := Letter{Subject: "Notice", Body: body}
	for _, o := range opts {
		o(&l)
	}
	return l
}
