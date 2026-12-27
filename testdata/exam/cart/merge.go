package cart

import (
	"context"
	"fmt"
	"slices"
	"strings"

	"example.com/exam/api"
	"example.com/exam/cart/store"
)

func mergeCarts(guest, user store.Cart) store.Cart {
	out := store.Cart{UserID: user.UserID, Promo: user.Promo}
	seen := map[string]bool{}
	for _, src := range [][]store.Line{user.Lines, guest.Lines} {
		for _, l := range src {
			if seen[l.SKU] {
				continue
			}
			seen[l.SKU] = true
			out.Lines = append(out.Lines, l)
		}
	}
	return out
}

// TGuestMerge prefers the lines of the signed-in user.
func TGuestMerge() {
	guest := store.Cart{
		UserID: "guest",
		Promo:  api.Remote(),
		Lines: []store.Line{
			{SKU: "1", Note: api.Remote()},
			{SKU: "2", Note: api.Remote()},
		},
	}
	user := store.Cart{UserID: "u5", Lines: []store.Line{{SKU: "1", Note: "mine"}}}
	got := mergeCarts(guest, user)
	api.Log(context.Background(), "shared sku", got.Lines[0].Note)
	api.Log(context.Background(), "guest only", got.Lines[1].Note)
	api.Log(context.Background(), "promo", got.Promo)
}

// TRemoveLine deletes one product and logs what is left.
func TRemoveLine() {
	c := &store.Cart{UserID: "u6"}
	c.Add(store.Line{SKU: "drop", Note: api.Remote()})
	c.Add(store.Line{SKU: "keep", Note: api.Remote()})
	c.Remove("drop")
	api.Log(context.Background(), "rest", c.Lines)
	api.Log(context.Background(), "owner", c.UserID)
}

type lineFormatter func(store.Line) string

func maskNote(next lineFormatter) lineFormatter {
	return func(l store.Line) string {
		l.Note = "***"
		return next(l)
	}
}

func plainLine(l store.Line) string {
	return fmt.Sprintf("%s x%d [%s]", l.SKU, l.Qty, l.Note)
}

// TMaskedFormatter formats a line with and without masking.
func TMaskedFormatter() {
	l := store.Line{
		SKU:  api.Remote(),
		Qty:  3,
		Note: api.Remote(),
	}
	public := maskNote(plainLine)
	api.Log(context.Background(), "public", public(l))
	api.Log(context.Background(), "internal", plainLine(l))
}

// TCheckoutSummary builds a text of all lines.
func TCheckoutSummary() {
	c := store.Cart{Lines: []store.Line{
		{SKU: "z", Offer: store.Offer{SellerID: api.Remote()}},
		{SKU: "a", Offer: store.Offer{SellerID: api.Remote(), Promo: "none"}},
	}}
	slices.SortFunc(c.Lines, func(a, b store.Line) int { return strings.Compare(a.SKU, b.SKU) })
	var sb strings.Builder
	for _, l := range c.Lines {
		fmt.Fprintf(&sb, "%s:%s;", l.SKU, l.Offer.SellerID)
	}
	api.Log(context.Background(), "summary", sb.String())
	api.Log(context.Background(), "cheapest seller", c.Lines[0].Offer.SellerID)
}
