// Package usecase holds the order scenarios.
package usecase

import (
	"fmt"

	"example.com/exam/orders/clients"
	"example.com/exam/orders/domain"
	"example.com/exam/orders/store"
)

type Audit interface {
	Record(action, subject string)
}

type Trail struct {
	Entries []string
}

func (t *Trail) Record(action, subject string) {
	t.Entries = append(t.Entries, action+":"+subject)
}

type Service struct {
	repo    *store.Memory
	gateway clients.PaymentGateway
	audit   Audit
}

func New(repo *store.Memory, gateway clients.PaymentGateway, audit Audit) *Service {
	return &Service{repo: repo, gateway: gateway, audit: audit}
}

func (s *Service) Create(o domain.Order) (domain.Order, error) {
	o.Status = domain.StatusNew
	if err := o.Validate(); err != nil {
		return domain.Order{}, fmt.Errorf("create order: %w", err)
	}
	s.repo.Save(o)
	s.audit.Record("create", o.ID)
	return o, nil
}

func (s *Service) Pay(id, cardToken string, amount int) (string, error) {
	o, err := s.repo.Get(id)
	if err != nil {
		return "", fmt.Errorf("pay: %w", err)
	}
	res, err := s.gateway.Charge(clients.ChargeRequest{OrderID: o.ID, CardToken: cardToken, Amount: amount})
	if err != nil {
		return "", fmt.Errorf("pay order for %s: %w", o.CustomerID, err)
	}
	if err := o.MoveTo(domain.StatusPaid); err != nil {
		return "", fmt.Errorf("pay: %w", err)
	}
	s.repo.Save(o)
	s.audit.Record("pay", res.Reference)
	return res.Reference, nil
}

type Patch struct {
	Address *string
	Comment *string
	Phone   *string
}

func (s *Service) Update(id string, p Patch) (domain.Order, error) {
	o, err := s.repo.Get(id)
	if err != nil {
		return o, fmt.Errorf("update: %w", err)
	}
	if p.Address != nil {
		o.Address = *p.Address
	}
	if p.Comment != nil {
		o.Comment = *p.Comment
	}
	if p.Phone != nil {
		o.Contact.Phone = *p.Phone
	}
	s.repo.Save(o)
	return o, nil
}

func (s *Service) Ship(id string) error {
	o, err := s.repo.Get(id)
	if err != nil {
		return fmt.Errorf("ship: %w", err)
	}
	if err := o.MoveTo(domain.StatusShipped); err != nil {
		return fmt.Errorf("ship: %w", err)
	}
	s.repo.Save(o)
	return nil
}
