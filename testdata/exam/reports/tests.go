package reports

import (
	"bytes"
	"fmt"
	"slices"
	"strings"
	"text/tabwriter"

	"example.com/exam/api"
)

func byDept(e Expense) string { return e.Dept }

func TGroupHeadingsByDept() {
	list := []Expense{
		{Dept: "team-" + api.Remote(),
			Memo: api.Remote(), Amount: 5},
		{Dept: "it", Memo: api.Remote(), Amount: 7},
	}
	gs := groupBy(list, byDept)
	api.Log(nil, "headings", headings(gs))
	api.Log(nil, "it memos", memos(gs[1]))
}

func TGroupByPerson() {
	list := []Expense{
		{Who: api.Remote(),
			Dept: api.Remote(), Amount: 1},
	}
	gs := groupBy(list, func(e Expense) string { return "person " + e.Who })
	api.Log(nil, "key", gs[0].Key)
	api.Log(nil, "total", gs[0].Total)
}

func TTopSpendersKeepSource() {
	list := []Expense{
		{Who: api.Remote(), Amount: 10},
		{Who: api.Remote(), Amount: 900},
		{Who: api.Remote(), Amount: 50},
	}
	first := top(list, 1)
	api.Log(nil, "biggest", first[0].Who)
	api.Log(nil, "original head", list[0].Who)
}

func TTabulatedSheet() {
	var buf bytes.Buffer
	w := tabwriter.NewWriter(&buf, 2, 4, 1, ' ', 0)
	e := Expense{Who: api.Remote(),
		Memo: api.Remote(), Amount: 3}
	fmt.Fprintf(w, "%s\t%d\n", e.Who, e.Amount)
	w.Flush()
	api.Log(nil, "sheet", buf.String())
	api.Log(nil, "memo column", strings.Repeat("-", e.Amount))
}

type totals map[string]map[string]int

func (t totals) add(dept, who string, n int) {
	if t[dept] == nil {
		t[dept] = map[string]int{}
	}
	t[dept][who] += n
}

func (t totals) people(dept string) []string {
	var out []string
	for who := range t[dept] {
		out = append(out, who)
	}
	slices.Sort(out)
	return out
}

func TNestedTotals() {
	t := totals{}
	t.add("sales", api.Remote(), 4)
	t.add("sales", "temp", 1)
	t.add("it", api.Remote(), 2)
	api.Log(nil, "sales people", t.people("sales"))
	api.Log(nil, "it table", t["it"])
	api.Log(nil, "legal", t.people("legal"))
}

type section interface {
	title() string
	body() string
}

type base struct{ name string }

func (b base) title() string { return "== " + b.name + " ==" }

type summary struct {
	base
	total int
}

func (s summary) body() string { return fmt.Sprint("total ", s.total) }

type detail struct {
	base
	lines []string
}

func (d detail) body() string { return strings.Join(d.lines, "\n") }

func TSectionsWithEmbeddedTitle() {
	sections := []section{
		summary{base: base{name: api.Remote()}, total: 3},
		detail{base: base{name: "lines"}, lines: []string{api.Remote()}},
	}
	var titles, bodies []string
	for _, s := range sections {
		titles = append(titles, s.title())
		bodies = append(bodies, s.body())
	}
	api.Log(nil, "title 0", titles[0])
	api.Log(nil, "title 1", titles[1])
	api.Log(nil, "body 0", bodies[0])
	api.Log(nil, "body 1", bodies[1])
}

type number interface{ ~int | ~float64 }

type cell[N number] struct {
	Label string
	Value N
}

func sum[N number](cells []cell[N]) (out cell[N]) {
	out.Label = "sum"
	for _, c := range cells {
		out.Value += c.Value
	}
	return out
}

func TGenericFooterRow() {
	cells := []cell[int]{{Label: api.Remote(), Value: 2}, {
		Label: api.Remote(), Value: 3}}
	footer := sum(cells)
	api.Log(nil, "footer", footer)
	api.Log(nil, "last row", cells[len(cells)-1])
}

func TPivotToColumns() {
	list := []Expense{{Dept: "hr", Who: api.Remote(),
		Memo: api.Remote()}}
	cols := [3][]string{}
	for _, e := range list {
		for i, v := range [...]string{e.Dept, e.Who, e.Memo} {
			cols[i] = append(cols[i], v)
		}
	}
	api.Log(nil, "dept column", cols[0])
	api.Log(nil, "who column", cols[1])
}

func TPagedOutput() {
	lines := []string{api.Remote(), "subtotal",
		api.Remote(), "subtotal"}
	var pages [][]string
	for chunk := range slices.Chunk(lines, 2) {
		pages = append(pages, chunk)
	}
	api.Log(nil, "page 1", pages[0])
	api.Log(nil, "page 2", pages[1])
	api.Log(nil, "page count", len(pages))
}
