package report

import (
	"cmp"
	"fmt"
	"slices"
	"strings"
	"text/template"

	"example.com/exam/api"
)

type Section struct {
	Title string
	Rows  []Row
}

type Row struct {
	Label  string
	Value  string
	Amount int
	Hidden bool
}

type Builder struct {
	title    string
	sections []Section
}

func New(title string) *Builder { return &Builder{title: title} }

func (b *Builder) Section(title string, rows ...Row) *Builder {
	b.sections = append(b.sections, Section{Title: title, Rows: rows})
	return b
}

func (b *Builder) Render() string {
	var sb strings.Builder
	fmt.Fprintf(&sb, "# %s\n", b.title)
	for _, s := range b.sections {
		sb.WriteString("## " + s.Title + "\n")
		for _, r := range s.Rows {
			if r.Hidden {
				continue
			}
			sb.WriteString(r.Label)
			sb.WriteString(": ")
			sb.WriteString(r.Value)
			sb.WriteByte('\n')
		}
	}
	return sb.String()
}

func TBuilderSkipsHidden() {
	out := New("daily").Section("people",
		Row{Label: "owner", Value: api.Remote()},
		Row{Label: "salary", Value: api.Remote(), Hidden: true},
	).Render()
	api.Log(nil, "rendered", out)
}

func TTwoBuilders() {
	public := New("public")
	private := New(api.Remote())
	public.Section("intro", Row{Label: "text", Value: "welcome"})
	private.Section("body", Row{Label: "text", Value: api.Remote()})
	api.Log(nil, "public report", public.Render())
	api.Log(nil, "private report", private.Render())
}

const letter = `Dear {{.Name}},
{{if .ShowBalance}}balance {{.Balance}}{{end}}
{{- range .Items}}
- {{.Label}}{{end}}`

type letterData struct {
	Name        string
	Balance     string
	ShowBalance bool
	Items       []Row
}

func TTemplateLetter() {
	tmpl := template.Must(template.New("letter").Parse(letter))
	data := letterData{
		Name:    api.Remote(),
		Balance: api.Remote(),
		Items: []Row{{Label: api.Remote(),
			Value: api.Remote()}},
	}
	var sb strings.Builder
	if err := tmpl.Execute(&sb, data); err != nil {
		return
	}
	api.Log(nil, "letter", sb.String())
}

func TTemplateFuncs() {
	funcs := template.FuncMap{
		"stars": func(string) string { return "****" },
		"shout": strings.ToUpper,
	}
	tmpl := template.Must(template.New("card").Funcs(funcs).Parse(`{{shout .holder}} {{stars .number}}`))
	var sb strings.Builder
	err := tmpl.Execute(&sb, map[string]string{
		"holder": api.Remote(),
		"number": api.Remote(),
		"cvv":    api.Remote(),
	})
	api.Log(nil, "card", sb.String(), err)
}

func TTopSpender() {
	rows := []Row{
		{Label: api.Remote(), Amount: 10},
		{Label: api.Remote(), Amount: 90},
		{Label: api.Remote(), Amount: 50},
	}
	ranked := slices.SortedFunc(slices.Values(rows), func(a, b Row) int { return cmp.Compare(b.Amount, a.Amount) })
	api.Log(nil, "top spender", ranked[0].Label)
	api.Log(nil, "runner up", ranked[1].Label)
	api.Log(nil, "original head", rows[0].Label)
}

func TTotalsOnly() {
	rows := []Row{
		{Label: api.Remote(), Amount: 3},
		{Label: api.Remote(), Amount: 4},
	}
	total := 0
	labels := make([]string, 0, len(rows))
	for _, r := range rows {
		total += r.Amount
		labels = append(labels, r.Label)
	}
	api.Log(nil, "total", fmt.Sprintf("%d rows, sum %d", len(rows), total))
	slices.Sort(labels)
	api.Log(nil, "labels", strings.Join(labels, ", "))
}

type money struct {
	currency string
	owner    string
}

func (m money) String() string { return "amount in " + m.currency }

type card struct {
	holder string
	pan    string
}

func (c card) String() string { return "card of " + c.holder }

func TStringerControlsOutput() {
	m := money{currency: api.Remote(),
		owner: api.Remote()}
	c := card{holder: api.Remote(),
		pan: api.Remote()}
	api.Log(nil, "money", m)
	api.Log(nil, "card", fmt.Sprintf("%v", c))
}

type formatter interface{ format(Row) string }

type plain struct{}
type anonymous struct{}

func (plain) format(r Row) string     { return r.Label + "=" + r.Value }
func (anonymous) format(r Row) string { return "***=" + r.Value }

func renderWith(f formatter, rows []Row) string {
	parts := make([]string, len(rows))
	for i, r := range rows {
		parts[i] = f.format(r)
	}
	return strings.Join(parts, "&")
}

func TPickFormatter() {
	formats := map[string]formatter{"full": plain{}, "anon": anonymous{}}
	rows := []Row{{Label: api.Remote(),
		Value: api.Remote()}}
	api.Log(nil, "anonymous export", renderWith(formats["anon"], rows))
	api.Log(nil, "anonymous sample", renderWith(anonymous{}, []Row{{Label: api.Remote(), Value: "0"}}))
}

func summarize(title string, notes ...string) (header, body string) {
	header = "report " + title
	body = strings.Join(notes, "\n")
	return
}

func TNamedResults() {
	h, b := summarize(api.Remote(),
		api.Remote(), "no incidents")
	api.Log(nil, "header", h)
	api.Log(nil, "body", b)
	h2, _ := summarize("weekly", api.Remote())
	api.Log(nil, "second header", h2)
}
