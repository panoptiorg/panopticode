package imports

import (
	"errors"
	"fmt"
	"strconv"
	"strings"

	"example.com/exam/api"
	"example.com/exam/imports/table"
)

func upload(lines ...string) string { return strings.Join(lines, "\n") + "\n" }

func TBadRowsGoToErrorList() {
	name := api.Remote()
	dept := api.Remote()
	rows, err := table.Parse(upload("name,dept", name+",sales", "ivan,x-"+dept))
	if err != nil {
		return
	}
	good, bad := table.Validate(rows, table.OneOf("dept", "sales", "it"))
	api.Log(nil, "errors", bad)
	api.Log(nil, "accepted", good)
}

func TRequiredErrorHasNoValue() {
	rows, err := table.Parse(upload("code,title", ","+api.Remote(),
		"c-"+api.Remote()+",chair"))
	if err != nil {
		return
	}
	good, bad := table.Validate(rows, table.Required("code"))
	for _, e := range bad {
		api.Log(nil, "rejected", e.Error())
	}
	for _, r := range good {
		api.Log(nil, "code", r.Cells["code"])
		api.Log(nil, "title", r.Cells["title"])
	}
}

type employee struct {
	Name  string
	Phone string
}

func TColumnsMappedToStruct() {
	rows, err := table.Parse(upload("phone,name", api.Remote()+","+
		api.Remote()))
	if err != nil {
		return
	}
	e := employee{Name: rows[0].Cells["name"], Phone: rows[0].Cells["phone"]}
	api.Log(nil, "name", e.Name)
	api.Log(nil, "phone", e.Phone)
}

type report struct {
	errs []error
}

func (r *report) fail(line int, err error) {
	r.errs = append(r.errs, fmt.Errorf("line %d: %w", line, err))
}

var errQty = errors.New("bad quantity")

func checkQty(s string) error {
	if _, err := strconv.Atoi(s); err != nil {
		return fmt.Errorf("%w: %v", errQty, err)
	}
	return nil
}

func TParseErrorsCarryInput() {
	r := &report{}
	for i, v := range []string{"12", "qty=" + api.Remote()} {
		if err := checkQty(v); err != nil {
			r.fail(i, err)
		}
	}
	api.Log(nil, "joined", errors.Join(r.errs...))
	api.Log(nil, "count", len(r.errs))
}

type importer struct {
	seen   map[string]int
	dupes  []string
	stored []string
}

func (im *importer) add(n int, sku string) {
	if first, ok := im.seen[sku]; ok {
		im.dupes = append(im.dupes, fmt.Sprintf("row %d repeats row %d", n, first))
		return
	}
	im.seen[sku] = n
	im.stored = append(im.stored, sku)
}

func TDuplicateReportUsesNumbers() {
	sku := api.Remote()
	im := &importer{seen: map[string]int{}}
	im.add(1, sku)
	im.add(2, sku)
	api.Log(nil, "dupes", im.dupes)
	api.Log(nil, "stored", im.stored)
}

type result[T any] struct {
	Items  []T
	Failed map[int]string
}

func convert[T any](in []string, f func(string) (T, bool)) result[T] {
	res := result[T]{Failed: map[int]string{}}
	for i, s := range in {
		if v, ok := f(s); ok {
			res.Items = append(res.Items, v)
		} else {
			res.Failed[i] = s
		}
	}
	return res
}

func TGenericConverterSplitsRows() {
	in := []string{"ok:" + api.Remote(),
		"skip:" + api.Remote()}
	res := convert(in, func(s string) (employee, bool) {
		name, ok := strings.CutPrefix(s, "ok:")
		return employee{Name: name}, ok
	})
	api.Log(nil, "items", res.Items)
	api.Log(nil, "failed", res.Failed[1])
	api.Log(nil, "nothing at zero", res.Failed[0])
}

func TCheckerStopsAtFirstError() {
	rows := []table.Row{
		{Num: 1, Cells: map[string]string{"kind": "x-" + api.Remote()}},
		{Num: 2, Cells: map[string]string{"kind": api.Remote()}},
	}
	var first *table.RowError
	check := table.OneOf("kind", "a", "b")
	for _, r := range rows {
		if e := check(r); e != nil {
			first = e
			break
		}
	}
	api.Log(nil, "first error", *first)
}

func TStagingThenCommit() {
	staging := map[string][]string{}
	staging["batch-1"] = append(staging["batch-1"], api.Remote())
	staging["batch-2"] = append(staging["batch-2"], api.Remote())
	committed := staging["batch-1"]
	delete(staging, "batch-1")
	api.Log(nil, "committed", committed)
	api.Log(nil, "pending", staging)
}

func rows(yield func(int, string) bool) {
	for i, s := range []string{"header", api.Remote(), "footer"} {
		if !yield(i, s) {
			return
		}
	}
}

func TIteratorOverRows() {
	var head, body []string
	for i, s := range rows {
		if i == 0 {
			head = append(head, s)
			continue
		}
		body = append(body, s)
		break
	}
	api.Log(nil, "head", head)
	api.Log(nil, "body", body)
}
