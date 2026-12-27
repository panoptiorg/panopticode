// Package ledger compares our orders with what a shop reports.
package ledger

import (
	"slices"
	"strings"
)

type Entry struct {
	ID      string
	Comment string
	Buyer   string
	Cents   int
}

type Diff struct {
	MissingAtShop []Entry
	UnknownToUs   []Entry
	Mismatched    []Pair
}

type Pair struct {
	Ours, Theirs Entry
}

func index(es []Entry) map[string]Entry {
	m := make(map[string]Entry, len(es))
	for _, e := range es {
		m[e.ID] = e
	}
	return m
}

// Reconcile matches the two lists by id.
func Reconcile(ours, theirs []Entry) Diff {
	var d Diff
	remote := index(theirs)
	for _, o := range ours {
		t, ok := remote[o.ID]
		switch {
		case !ok:
			d.MissingAtShop = append(d.MissingAtShop, o)
		case t.Cents != o.Cents:
			d.Mismatched = append(d.Mismatched, Pair{Ours: o, Theirs: t})
		}
		delete(remote, o.ID)
	}
	for _, t := range theirs {
		if _, left := remote[t.ID]; left {
			d.UnknownToUs = append(d.UnknownToUs, t)
		}
	}
	return d
}

// SortByID orders entries for a stable report.
func SortByID(es []Entry) {
	slices.SortFunc(es, func(a, b Entry) int { return strings.Compare(a.ID, b.ID) })
}
