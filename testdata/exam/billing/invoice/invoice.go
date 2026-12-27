// Package invoice is the invoice aggregate.
package invoice

import (
	"cmp"
	"fmt"
	"slices"
	"sort"
)

type Line struct {
	Title string
	Price int
	Qty   int
}

type Party struct {
	Name  string
	TaxID string
	Bank  Requisites
}

type Requisites struct {
	Account string
	BIC     string
}

type Invoice struct {
	Number string
	Seller Party
	Buyer  Party
	Lines  []Line
	Memo   string
	Meta   map[string]string
}

func (i Invoice) Total() int {
	sum := 0
	for _, l := range i.Lines {
		sum += l.Price * l.Qty
	}
	return sum
}

// Sorted returns the lines ordered by price, the invoice is left as it is.
func (i Invoice) Sorted() []Line {
	out := slices.Clone(i.Lines)
	slices.SortFunc(out, func(a, b Line) int { return cmp.Compare(a.Price, b.Price) })
	return out
}

func (i *Invoice) SortByTitleLength(length func(Line) int) {
	sort.SliceStable(i.Lines, func(a, b int) bool { return length(i.Lines[a]) < length(i.Lines[b]) })
}

type FieldError struct {
	Field string
	Value string
}

func (f FieldError) Error() string { return fmt.Sprintf("field %s: bad value %q", f.Field, f.Value) }

// Check returns the first bad field of the invoice.
func (i Invoice) Check() error {
	if i.Seller.TaxID == "" {
		return FieldError{Field: "seller.tax_id", Value: i.Seller.Name}
	}
	if i.Buyer.TaxID == "" {
		return FieldError{Field: "buyer.tax_id", Value: i.Buyer.Name}
	}
	return nil
}
