// Package search filters, sorts and pages offers.
package search

import (
	"cmp"
	"slices"
	"strings"
)

// Offer is a line of the search result.
type Offer struct {
	SKU    string
	Title  string
	Seller string
	Region string
	Price  int
	Hidden bool
}

// Filter keeps the matching offers.
func Filter[T any](list []T, keep func(T) bool) []T {
	var out []T
	for _, v := range list {
		if keep(v) {
			out = append(out, v)
		}
	}
	return out
}

// Map converts every element.
func Map[T, U any](list []T, f func(T) U) []U {
	out := make([]U, 0, len(list))
	for _, v := range list {
		out = append(out, f(v))
	}
	return out
}

// Paginate returns one page and the number of the next one.
func Paginate[T any](list []T, page, size int) ([]T, int) {
	from := page * size
	if from >= len(list) {
		return nil, 0
	}
	to := min(from+size, len(list))
	next := 0
	if to < len(list) {
		next = page + 1
	}
	return list[from:to], next
}

// Cheapest sorts a copy by price.
func Cheapest(list []Offer) []Offer {
	c := slices.Clone(list)
	slices.SortFunc(c, func(a, b Offer) int { return cmp.Compare(a.Price, b.Price) })
	return c
}

// Titles joins the titles.
func Titles(list []Offer) string {
	return strings.Join(Map(list, func(o Offer) string { return o.Title }), ", ")
}

// Visible drops hidden offers.
func Visible(list []Offer) []Offer {
	return Filter(list, func(o Offer) bool { return !o.Hidden })
}
