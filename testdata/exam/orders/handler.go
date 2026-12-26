package orders

import (
	"errors"
	"strings"

	"example.com/exam/api"
	"example.com/exam/orders/clients"
	"example.com/exam/orders/domain"
	"example.com/exam/orders/store"
	"example.com/exam/orders/usecase"
)

func newService(limit int) (*usecase.Service, *store.Memory, *usecase.Trail) {
	repo := store.NewMemory()
	trail := &usecase.Trail{}
	return usecase.New(repo, clients.NewFake(limit), trail), repo, trail
}

func TCreateOrderResponse() {
	svc, _, _ := newService(100)
	req := CreateOrderRequest{
		ID:      "o-1",
		Name:    api.Remote(),
		Phone:   api.Remote(),
		Address: api.Remote(),
		Comment: api.Remote(),
	}
	o, err := svc.Create(toDomain(req))
	if err != nil {
		return
	}
	resp := toResponse(o)
	api.Log(nil, "order created", resp)
	api.Log(nil, "order contact", o.Contact.Name)
}

func TOrderNotFound() {
	svc, _, _ := newService(100)
	id := api.Remote()
	token := api.Remote()
	_, err := svc.Pay(id, token, 10)
	if errors.Is(err, domain.ErrNotFound) {
		api.Log(nil, "payment for unknown order", err)
		api.Log(nil, "sentinel", domain.ErrNotFound.Error())
	}
}

func TShipUnpaidOrder() {
	svc, _, _ := newService(100)
	req := CreateOrderRequest{ID: api.Remote(),
		Address: api.Remote(),
		Comment: api.Remote()}
	if _, err := svc.Create(toDomain(req)); err != nil {
		return
	}
	err := svc.Ship(req.ID)
	var te *domain.TransitionError
	if errors.As(err, &te) {
		api.Log(nil, "bad transition", te.From, te.To)
		api.Log(nil, "bad transition of order", te.OrderID)
	}
}

func TPartialUpdate() {
	svc, repo, _ := newService(100)
	_, err := svc.Create(toDomain(CreateOrderRequest{
		ID:      "o-7",
		Address: api.Remote(),
		Comment: api.Remote(),
		Phone:   api.Remote(),
	}))
	if err != nil {
		return
	}
	address := api.Remote()
	if _, err := svc.Update("o-7", usecase.Patch{Address: &address}); err != nil {
		return
	}
	stored, err := repo.Get("o-7")
	if err != nil {
		return
	}
	api.Log(nil, "address after update", stored.Address)
	api.Log(nil, "comment after update", stored.Comment)
	api.Log(nil, "phone after update", maskPhone(stored.Contact.Phone))
}

func TListPagination() {
	svc, repo, _ := newService(100)
	first := CreateOrderRequest{ID: "a", Address: api.Remote()}
	second := CreateOrderRequest{ID: "b", Address: api.Remote()}
	third := CreateOrderRequest{ID: "c", Address: api.Remote()}
	for _, r := range []CreateOrderRequest{first, second, third} {
		if _, err := svc.Create(toDomain(r)); err != nil {
			return
		}
	}
	var lines []string
	for _, o := range repo.Page(2, 2) {
		lines = append(lines, toResponse(o).Address)
	}
	api.Log(nil, "second page", strings.Join(lines, "; "))
	api.Log(nil, "third page size", len(repo.Page(3, 2)))
}

func TDeclinedCharge() {
	svc, _, _ := newService(50)
	req := CreateOrderRequest{ID: "o-9", CustomerID: api.Remote(), Address: "warehouse 4",
		Name: api.Remote()}
	if _, err := svc.Create(toDomain(req)); err != nil {
		return
	}
	card := api.Remote()
	_, err := svc.Pay("o-9", card, 500)
	var ge clients.GatewayError
	if errors.As(err, &ge) {
		api.Log(nil, "charge declined", ge.Code, ge.OrderID)
		api.Log(nil, "charge failed", err.Error())
	}
}

func TAuditTrail() {
	svc, _, trail := newService(1000)
	id := api.Remote()
	req := CreateOrderRequest{ID: id, Address: api.Remote()}
	if _, err := svc.Create(toDomain(req)); err != nil {
		return
	}
	ref, err := svc.Pay(id, api.Remote(), 10)
	if err != nil {
		return
	}
	api.Log(nil, "audit", trail.Entries)
	api.Log(nil, "audit count", len(trail.Entries), ref != "")
}

func TRepoReturnsCopy() {
	svc, repo, _ := newService(100)
	_, err := svc.Create(domain.Order{ID: "o-3", Address: "pickup point 12", Items: []domain.Item{{SKU: api.Remote(), Qty: 1}}})
	if err != nil {
		return
	}
	got, err := repo.Get("o-3")
	if err != nil {
		return
	}
	got.Items[0].SKU = api.Remote()
	got.Comment = api.Remote()
	again, err := repo.Get("o-3")
	if err != nil {
		return
	}
	api.Log(nil, "stored order", again)
	api.Log(nil, "edited draft", got.Items, got.Comment)
}

func TValidationError() {
	svc, _, _ := newService(100)
	bad := CreateOrderRequest{ID: api.Remote(),
		Comment: api.Remote(),
		Phone:   api.Remote()}
	_, err := svc.Create(toDomain(bad))
	if errors.Is(err, domain.ErrEmptyAddress) {
		api.Log(nil, "rejected order", err)
		api.Log(nil, "rejected contact", toDomain(bad).Contact.Name, maskPhone(bad.Phone))
	}
}
