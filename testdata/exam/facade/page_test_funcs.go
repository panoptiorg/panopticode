package facade

import (
	"context"

	"example.com/exam/api"
	"example.com/exam/facade/clients"
	"example.com/exam/facade/page"
)

func catalogWith(title, internal string) clients.FakeCatalog {
	return clients.FakeCatalog{Card: clients.Info{Title: title, Internal: internal, Description: "good"}}
}

// TPageMerge builds a full page from three services.
func TPageMerge() {
	offers := clients.FakeOffers{Items: []clients.Offer{
		{Seller: api.Remote(), Price: 200},
		{Seller: api.Remote(), Price: 100},
	}}
	f := page.New(
		catalogWith(
			api.Remote(),
			api.Remote()),
		offers,
		clients.FakeLogistics{Depot: api.Remote()},
	)
	p := f.Build(context.Background(), page.Request{SKU: "s1", City: "Kazan"})
	api.Log(context.Background(), "page", p)
	api.Log(context.Background(), "best seller", p.Best.Seller)
	api.Log(context.Background(), "delivery", p.Delivery)
}

// TCatalogFailure maps the error to a code and keeps the text as the reason.
func TCatalogFailure() {
	broken := clients.Broken{Err: clients.ErrNotFound, Addr: api.Remote()}
	f := page.New(broken, clients.FakeOffers{}, clients.FakeLogistics{})
	p := f.Build(context.Background(), page.Request{
		SKU:     api.Remote(),
		City:    api.Remote(),
		Session: api.Remote(),
	})
	api.Log(context.Background(), "code", p.Code)
	api.Log(context.Background(), "reason", p.Reason)
	api.Log(context.Background(), "title", p.Title)
}

// TOffersDown keeps the page and records a warning.
func TOffersDown() {
	f := page.New(
		catalogWith(api.Remote(), ""),
		clients.Broken{Err: clients.ErrTimeout, Addr: api.Remote()},
		clients.FakeLogistics{},
	)
	p := f.Build(context.Background(), page.Request{SKU: "s2", City: api.Remote()})
	api.Log(context.Background(), "title", p.Title)
	api.Log(context.Background(), "warnings", p.Warnings)
	api.Log(context.Background(), "best", p.Best)
	api.Log(context.Background(), "delivery", p.Delivery)
}

// TDeliveryDefault uses the configured text when logistics fails.
func TDeliveryDefault() {
	f := page.New(
		catalogWith("kettle", api.Remote()),
		clients.FakeOffers{},
		clients.Broken{Err: clients.ErrTimeout},
	)
	f.SetDefaultDelivery(api.Remote())
	p := f.Build(context.Background(), page.Request{SKU: "s3", City: api.Remote()})
	api.Log(context.Background(), "delivery", p.Delivery)
	api.Log(context.Background(), "title", p.Title)
}

// TCachedPage answers the second city from the cache.
func TCachedPage() {
	f := page.New(catalogWith("lamp", ""), clients.FakeOffers{}, clients.FakeLogistics{})
	ctx := context.Background()
	first := f.Build(ctx, page.Request{SKU: "s4", City: api.Remote()})
	second := f.Build(ctx, page.Request{SKU: "s4", City: api.Remote()})
	f.Forget("s4")
	third := f.Build(ctx, page.Request{SKU: "s4", City: api.Remote()})
	api.Log(ctx, "first", first.Delivery)
	api.Log(ctx, "second", second.Delivery)
	api.Log(ctx, "third", third.Delivery)
}

// TSwappedOffers replaces the offers client between two calls.
func TSwappedOffers() {
	old := clients.FakeOffers{Items: []clients.Offer{{Note: api.Remote()}}}
	f := page.New(catalogWith("desk", ""), old, clients.FakeLogistics{})
	before := f.Build(context.Background(), page.Request{SKU: "s5"})
	f.SetOffers(clients.FakeOffers{Items: []clients.Offer{{Note: api.Remote()}}})
	after := f.Build(context.Background(), page.Request{SKU: "s6"})
	api.Log(context.Background(), "before", before.Best.Note)
	api.Log(context.Background(), "after", after.Best.Note)
}
