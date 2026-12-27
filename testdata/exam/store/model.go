package store

import (
	"example.com/exam/store/cache"
	"example.com/exam/store/repo"
)

type Customer struct {
	ID     string
	Name   string
	Email  string
	Tenant string
}

func (c Customer) Key() string { return c.ID }

type Session struct {
	ID     int
	Device string
	Secret string
}

func (s *Session) Key() int { return s.ID }

type CustomerService struct {
	repo  *repo.Repo[string, Customer]
	cache *cache.Cache[string, Customer]
}

func NewCustomerService() *CustomerService {
	return &CustomerService{repo: repo.New[string, Customer](), cache: cache.New[string, Customer]()}
}

func (s *CustomerService) Register(c Customer) {
	s.repo.Save(c)
	s.cache.Set(c.ID, c)
}

func (s *CustomerService) Find(id string) (Customer, error) {
	return s.cache.GetOrLoad(id, s.repo.Get)
}

func (s *CustomerService) Remove(id string) {
	s.repo.Delete(id)
	s.cache.Invalidate(id)
}

func (s *CustomerService) Anonymize(id string) error {
	defer s.cache.Invalidate(id)
	return s.repo.Update(id, func(c *Customer) {
		c.Name = "anonymous"
		c.Email = ""
	})
}
