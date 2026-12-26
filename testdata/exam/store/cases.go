package store

import (
	"strings"

	"example.com/exam/api"
	"example.com/exam/store/cache"
	"example.com/exam/store/repo"
)

func TGetByID() {
	r := repo.New[string, Customer]()
	r.Save(Customer{ID: "c1", Name: api.Remote()})
	r.Save(Customer{ID: "c2", Name: api.Remote()})
	c, err := r.Get("c2")
	if err != nil {
		return
	}
	api.Log(nil, "customer", c.Name)
	_, err = r.Get("c3")
	api.Log(nil, "lookup c3", err)
}

func TAnonymize() {
	s := NewCustomerService()
	s.Register(Customer{
		ID:     "c7",
		Name:   api.Remote(),
		Email:  api.Remote(),
		Tenant: api.Remote(),
	})
	before, _ := s.Find("c7")
	api.Log(nil, "before", before.Email)
	if err := s.Anonymize("c7"); err != nil {
		return
	}
	after, _ := s.Find("c7")
	api.Log(nil, "after", after)
}

func TCacheFirstLoadWins() {
	c := cache.New[string, string]()
	load := func(value string) func(string) (string, error) {
		return func(k string) (string, error) { return k + "=" + value, nil }
	}
	first, _ := c.GetOrLoad("rate", load(api.Remote()))
	second, _ := c.GetOrLoad("rate", load(api.Remote()))
	other, _ := c.GetOrLoad("limit", load(api.Remote()))
	api.Log(nil, "rate", first, second)
	api.Log(nil, "limit", other, c.Hits)
}

func TInvalidateReload() {
	c := cache.New[int, []string]()
	c.Set(1, []string{api.Remote()})
	c.Set(2, []string{api.Remote()})
	c.Invalidate(1)
	v, _ := c.GetOrLoad(1, func(int) ([]string, error) {
		return []string{strings.ToUpper(api.Remote())}, nil
	})
	api.Log(nil, "reloaded", v)
	kept, ok := c.Get(2)
	api.Log(nil, "kept", kept, ok)
}

func TFindByTenant() {
	r := repo.New[string, Customer]()
	r.Save(Customer{ID: "a", Tenant: "acme", Email: api.Remote()})
	r.Save(Customer{ID: "b", Tenant: "globex", Email: api.Remote()})
	r.Save(Customer{ID: "c", Tenant: "acme", Email: "static@acme.test"})
	var emails []string
	for _, c := range r.Find(func(c Customer) bool { return c.Tenant == "globex" }) {
		emails = append(emails, c.Email)
	}
	api.Log(nil, "globex recipients", strings.Join(emails, ";"))
	acme := r.Find(func(c Customer) bool { return c.Tenant == "acme" })
	api.Log(nil, "first acme", acme[0].ID, len(acme))
}

func TValueRowsAreCopies() {
	r := repo.New[string, Customer]()
	r.Save(Customer{ID: "v", Name: api.Remote()})
	got, _ := r.Get("v")
	got.Email = api.Remote()
	stored, _ := r.Get("v")
	api.Log(nil, "stored", stored)
	api.Log(nil, "local copy", got.Email)
}

func TPointerRowsAreShared() {
	r := repo.New[int, *Session]()
	r.Save(&Session{ID: 1, Device: "web"})
	r.Save(&Session{ID: 2, Device: "tv"})
	s, _ := r.Get(1)
	s.Secret = api.Remote()
	again, _ := r.Get(1)
	api.Log(nil, "session one", *again)
	two, _ := r.Get(2)
	two.Device = api.Remote()
	api.Log(nil, "session two secret", two.Secret)
}

func TRemoveCustomer() {
	s := NewCustomerService()
	s.Register(Customer{ID: "x", Name: api.Remote()})
	s.Register(Customer{ID: "y", Name: api.Remote()})
	s.Remove("x")
	gone, err := s.Find("x")
	api.Log(nil, "removed", gone, err)
	left, _ := s.Find("y")
	api.Log(nil, "remaining", left.Name)
}

func TSecondaryIndex() {
	r := repo.New[string, Customer]()
	byTenant := repo.NewIndex(r, func(c Customer) string { return c.Tenant })
	r.Save(Customer{ID: "1", Tenant: "north", Name: api.Remote()})
	r.Save(Customer{ID: "2", Tenant: "south", Name: api.Remote()})
	for _, c := range byTenant.Lookup("north") {
		api.Log(nil, "north member", c.Name)
	}
	api.Log(nil, "unknown tenant", byTenant.Lookup("west"))
}

func TSaveHook() {
	r := repo.New[string, Customer]()
	var ids, mails []string
	r.OnSave(func(c Customer) { ids = append(ids, c.ID) })
	r.OnSave(func(c Customer) { mails = append(mails, c.Email) })
	r.Save(Customer{
		ID:    api.Remote(),
		Email: api.Remote(),
		Name:  api.Remote(),
	})
	api.Log(nil, "indexed ids", ids)
	api.Log(nil, "mail queue", mails)
}
