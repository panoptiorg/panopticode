// Package table reads uploaded tables and checks them row by row.
package table

import (
	"encoding/csv"
	"fmt"
	"strings"
)

type Row struct {
	Num   int
	Cells map[string]string
}

type RowError struct {
	Num    int
	Column string
	Value  string
	Msg    string
}

func (e RowError) Error() string {
	return fmt.Sprintf("row %d, column %s: %s (%q)", e.Num, e.Column, e.Msg, e.Value)
}

type Check func(Row) *RowError

func Parse(data string) ([]Row, error) {
	recs, err := csv.NewReader(strings.NewReader(data)).ReadAll()
	if err != nil {
		return nil, err
	}
	head := recs[0]
	var rows []Row
	for i, rec := range recs[1:] {
		r := Row{Num: i + 1, Cells: map[string]string{}}
		for j, h := range head {
			r.Cells[h] = rec[j]
		}
		rows = append(rows, r)
	}
	return rows, nil
}

func Required(col string) Check {
	return func(r Row) *RowError {
		if r.Cells[col] == "" {
			return &RowError{Num: r.Num, Column: col, Msg: "required"}
		}
		return nil
	}
}

func OneOf(col string, allowed ...string) Check {
	return func(r Row) *RowError {
		for _, a := range allowed {
			if r.Cells[col] == a {
				return nil
			}
		}
		return &RowError{Num: r.Num, Column: col, Value: r.Cells[col], Msg: "not allowed"}
	}
}

func Validate(rows []Row, checks ...Check) (good []Row, bad []RowError) {
	for _, r := range rows {
		ok := true
		for _, c := range checks {
			if e := c(r); e != nil {
				bad = append(bad, *e)
				ok = false
			}
		}
		if ok {
			good = append(good, r)
		}
	}
	return good, bad
}
