// Package shop synchronises orders with partner shops.
package shop

import (
	"cmp"
	"context"
	"maps"
	"slices"
	"strings"

	"example.com/exam/api"
	"example.com/exam/shop/batch"
	"example.com/exam/shop/ledger"
)

func TMissingAtShop() {
	ctx := context.Background()
	ours := []ledger.Entry{
		{ID: "1", Cents: 10, Comment: api.Remote()},
		{ID: "2", Cents: 20, Comment: api.Remote()},
	}
	theirs := []ledger.Entry{
		{ID: "1", Cents: 10, Comment: api.Remote()},
		{ID: "3", Cents: 5, Comment: api.Remote()},
	}
	d := ledger.Reconcile(ours, theirs)
	api.Log(ctx, "missing", "rows", d.MissingAtShop)
	api.Log(ctx, "unknown", "rows", d.UnknownToUs)
	api.Log(ctx, "mismatched", "rows", d.Mismatched)
}

func TMismatchedSum() {
	ctx := context.Background()
	mine := ledger.Entry{ID: "9", Cents: 100, Buyer: api.Remote()}
	shops := ledger.Entry{ID: "9", Cents: 90}
	shops.Buyer = api.Remote()
	shops.Comment = api.Remote()
	d := ledger.Reconcile([]ledger.Entry{mine}, []ledger.Entry{shops})
	for _, p := range d.Mismatched {
		api.Log(ctx, "ours", "buyer", p.Ours.Buyer)
		api.Log(ctx, "theirs", "comment", p.Theirs.Comment)
		api.Log(ctx, "delta", "cents", p.Ours.Cents-p.Theirs.Cents)
	}
}

func TChunkedUpload() {
	ctx := context.Background()
	skus := []string{
		"sku-a",
		"sku-b",
		api.Remote(),
		"sku-d",
		"sku-e",
	}
	for n, part := range batch.Chunks(skus, 2) {
		if n == 0 {
			api.Log(ctx, "first portion", "skus", part)
			continue
		}
		api.Log(ctx, "portion", "n", n, "skus", strings.Join(part, ","))
	}
	api.Log(ctx, "tail", "last", skus[len(skus)-1])
}

func TCollectorFlush() {
	ctx := context.Background()
	var portions []string
	c := &batch.Collector[ledger.Entry]{Size: 2, Flush: func(es []ledger.Entry) {
		names := make([]string, 0, len(es))
		for _, e := range es {
			names = append(names, e.Buyer)
		}
		portions = append(portions, strings.Join(names, "+"))
	}}
	c.Add(ledger.Entry{
		Buyer:   api.Remote(),
		Comment: api.Remote(),
	})
	c.Add(ledger.Entry{Buyer: "guest"})
	c.Add(ledger.Entry{Buyer: api.Remote()})
	c.Close()
	api.Log(ctx, "portion one", "buyers", portions[0])
	api.Log(ctx, "portion two", "buyers", portions[1])
}

func TSortedReport() {
	ctx := context.Background()
	es := []ledger.Entry{
		{ID: "c", Comment: api.Remote()},
		{ID: "a", Comment: api.Remote()},
		{ID: "b", Comment: "none"},
	}
	ledger.SortByID(es)
	api.Log(ctx, "first", "comment", es[0].Comment)
	api.Log(ctx, "middle", "comment", es[1].Comment)
	api.Log(ctx, "last", "comment", es[2].Comment)
}

type shopStock map[string]int

func TStockKeys() {
	ctx := context.Background()
	stock := shopStock{}
	stock[api.Remote()] = 3
	stock["apple"] = 1
	prices := map[string]string{"apple": "1.00"}
	prices["banana"] = api.Remote()
	names := slices.Sorted(maps.Keys(stock))
	api.Log(ctx, "stock", "names", names)
	api.Log(ctx, "stock", "apple", stock["apple"])
	api.Log(ctx, "price", "apple", prices["apple"])
	api.Log(ctx, "price", "banana", prices["banana"])
}

func TBestOffer() {
	ctx := context.Background()
	type offer struct {
		Shop  string
		Price int
		Promo string
	}
	offers := []offer{
		{Shop: "north", Price: 30, Promo: api.Remote()},
		{Shop: "south", Price: 10, Promo: api.Remote()},
		{Shop: "east", Price: 20},
	}
	best := slices.MinFunc(offers, func(a, b offer) int { return cmp.Compare(a.Price, b.Price) })
	api.Log(ctx, "best", "offer", best)
	worst := slices.MaxFunc(offers, func(a, b offer) int { return cmp.Compare(a.Price, b.Price) })
	api.Log(ctx, "worst", "offer", worst)
	api.Log(ctx, "count", "offers", len(offers), "cheap", best.Price)
}

func TDedupByID() {
	ctx := context.Background()
	incoming := []ledger.Entry{
		{ID: "x", Comment: api.Remote()},
		{ID: "y", Comment: "y-first"},
		{ID: "x", Comment: api.Remote()},
		{ID: "y", Comment: api.Remote()},
	}
	seen := map[string]bool{}
	var unique, dropped []ledger.Entry
	for _, e := range incoming {
		if seen[e.ID] {
			dropped = append(dropped, e)
			continue
		}
		seen[e.ID] = true
		unique = append(unique, e)
	}
	api.Log(ctx, "kept", "rows", unique)
	api.Log(ctx, "dropped", "rows", dropped)
	api.Log(ctx, "ids", "seen", seen)
}
