package cart

import (
	"context"
	"log/slog"

	"example.com/exam/api"
	"example.com/exam/cart/store"
)

// Service changes carts.
type Service struct {
	repo  *store.Repo
	audit []string
}

// NewService wires the service to a repository.
func NewService(repo *store.Repo) *Service {
	return &Service{repo: repo}
}

// AddLine puts a line into the cart of the user.
func (s *Service) AddLine(user string, l store.Line) {
	s.repo.Load(user).Add(l)
	s.audit = append(s.audit, "add "+l.SKU)
}

// ApplyPromo stores the promo code on the cart.
func (s *Service) ApplyPromo(user, code string) {
	c := s.repo.Load(user)
	c.Promo = code
	s.audit = append(s.audit, "promo")
}

// TAddAndSnapshot adds a line and reads the copy back.
func TAddAndSnapshot() {
	svc := NewService(store.NewRepo())
	svc.AddLine("u1", store.Line{
		SKU:  "sku-1",
		Qty:  2,
		Note: api.Remote(),
		Offer: store.Offer{
			SellerID: "s-1",
			Promo:    api.Remote(),
		},
	})
	snap := svc.repo.Snapshot("u1")
	api.Log(context.Background(), "note", snap.Lines[0].Note)
	api.Log(context.Background(), "offer", snap.Lines[0].Offer)
	api.Log(context.Background(), "audit", svc.audit)
	api.Log(context.Background(), "owner", slog.String("user", snap.UserID))
}

// TPromoNotAudited keeps the promo code out of the audit trail.
func TPromoNotAudited() {
	svc := NewService(store.NewRepo())
	code := api.Remote()
	sku := api.Remote()
	svc.AddLine("u2", store.Line{SKU: sku, Qty: 1})
	svc.ApplyPromo("u2", code)
	api.Log(context.Background(), "audit", svc.audit)
	api.Log(context.Background(), "promo", svc.repo.Load("u2").Promo)
}

// TSnapshotIsolation shows that a later change does not reach the copy.
func TSnapshotIsolation() {
	repo := store.NewRepo()
	c := repo.Load("u3")
	c.Promo = api.Remote()
	before := repo.Snapshot("u3")
	c.Promo = api.Remote()
	api.Log(context.Background(), "before", before.Promo)
	api.Log(context.Background(), "after", repo.Load("u3").Promo)
}

// TPointerAliasing changes a line through a pointer into the slice.
func TPointerAliasing() {
	repo := store.NewRepo()
	c := repo.Load("u4")
	c.Add(store.Line{SKU: "a", Note: api.Remote()})
	c.Add(store.Line{SKU: "b", Note: "plain"})
	second := &c.Lines[1]
	second.Note = api.Remote()
	for i, l := range repo.Load("u4").Lines {
		if i == 0 {
			api.Log(context.Background(), "first", l.Note)
		} else {
			api.Log(context.Background(), "second", l.Note)
		}
	}
}
