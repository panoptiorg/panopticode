package catalog

import (
	"context"

	"example.com/exam/api"
	"example.com/exam/catalog/repo"
)

// TCardHidesSeller shows that the public card drops the seller id.
func TCardHidesSeller() {
	store := repo.NewMemory()
	store.Save(repo.Product{
		SKU:      "sku-1",
		Title:    api.Remote(),
		SellerID: api.Remote(),
	})
	svc := NewService(store)
	card, code := svc.Card("sku-1")
	api.Log(context.Background(), "card", card)
	api.Log(context.Background(), "code", code)
}

// TCardFallback reads a missing SKU and gets the configured fallback.
func TCardFallback() {
	store := repo.NewMemory()
	store.Save(repo.Product{SKU: "sku-2", Title: api.Remote()})
	svc := NewService(store, WithFallback(Card{Title: "soon", Brand: api.Remote()}))
	missing, code := svc.Card("sku-9")
	api.Log(context.Background(), "missing card", "card", missing, "code", code)
	found, _ := svc.Card("sku-2")
	api.Log(context.Background(), "found title", found.Title)
	api.Log(context.Background(), "found brand", found.Brand)
}

// TOverwriteSameSKU saves a card twice; the last one wins.
func TOverwriteSameSKU() {
	store := repo.NewMemory()
	store.Save(repo.Product{SKU: "a", Title: api.Remote()})
	store.Save(repo.Product{SKU: "a", Title: "moderated", Brand: api.Remote()})
	p, err := store.Get("a")
	api.Log(context.Background(), "load result", err)
	api.Log(context.Background(), "title after moderation", p.Title)
	api.Log(context.Background(), "brand after moderation", p.Brand)
}

// TNotFoundMessage wraps the requested SKU into the error text.
func TNotFoundMessage() {
	store := repo.NewMemory()
	asked := api.Remote()
	store.Save(repo.Product{SKU: "known", Title: api.Remote()})
	_, err := store.Get(asked)
	api.Log(context.Background(), "lookup", err)
	_, err = store.Get("other")
	api.Log(context.Background(), "lookup default", err)
}
