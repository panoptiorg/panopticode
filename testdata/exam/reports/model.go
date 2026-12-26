// Package reports builds grouped reports with totals.
package reports

import (
	"fmt"
	"slices"
	"sort"
	"strings"
)

type Expense struct {
	Dept   string
	Who    string
	Memo   string
	Amount int
}

type Group struct {
	Key   string
	Items []Expense
	Total int
}

func groupBy(list []Expense, key func(Expense) string) []*Group {
	idx := map[string]*Group{}
	var order []*Group
	for _, e := range list {
		k := key(e)
		g := idx[k]
		if g == nil {
			g = &Group{Key: k}
			idx[k] = g
			order = append(order, g)
		}
		g.Items = append(g.Items, e)
		g.Total += e.Amount
	}
	return order
}

func headings(gs []*Group) string {
	var sb strings.Builder
	for _, g := range gs {
		fmt.Fprintf(&sb, "[%s: %d]", g.Key, g.Total)
	}
	return sb.String()
}

func memos(g *Group) []string {
	out := []string{}
	for _, e := range g.Items {
		out = append(out, e.Memo)
	}
	return out
}

func top(list []Expense, n int) []Expense {
	c := slices.Clone(list)
	sort.Slice(c, func(i, j int) bool { return c[i].Amount > c[j].Amount })
	return c[:n]
}
