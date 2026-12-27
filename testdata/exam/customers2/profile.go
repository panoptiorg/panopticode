package customers2

import (
	"errors"
	"slices"
	"strings"

	"example.com/exam/api"
	"example.com/exam/customers2/audit"
	"example.com/exam/customers2/model"
	"example.com/exam/customers2/registry"
)

func TProfileJSONHidesSecrets() {
	c := model.Customer{
		ID:       "c-1",
		Name:     api.Remote(),
		Phone:    model.Phone(api.Remote()),
		Password: api.Remote(),
	}
	api.Log(nil, "profile json", c.JSON())
	api.Log(nil, "profile struct name", c.Name)
}

func TPublicView() {
	c := model.Customer{
		ID:       api.Remote(),
		Email:    api.Remote(),
		Password: api.Remote(),
		Passport: &model.Passport{Series: api.Remote(),
			Number: api.Remote()},
	}
	public := c.Public()
	api.Log(nil, "partner view", public)
	api.Log(nil, "source record email", c.Email)
}

func TPassportInJSON() {
	c := model.Customer{
		ID: "c-3",
		Passport: &model.Passport{Series: api.Remote(),
			Number: api.Remote()},
	}
	full := c.JSON()
	short := c.Public().JSON()
	api.Log(nil, "back office", full)
	api.Log(nil, "partner", short)
	api.Log(nil, "printed struct", c)
}

func TEmailLookup() {
	r := registry.New()
	email := api.Remote()
	r.Add(model.Customer{ID: "c-4", Email: model.NormalizeEmail(email), Name: api.Remote()})
	found, err := r.ByEmail("  " + email + " ")
	if err != nil {
		return
	}
	api.Log(nil, "found by email", found.Name)
	_, err = r.ByEmail(api.Remote())
	if errors.Is(err, registry.ErrUnknown) {
		api.Log(nil, "lookup failed", err)
		api.Log(nil, "lookup sentinel", registry.ErrUnknown)
	}
}

func TMergeDuplicates() {
	r := registry.New()
	keep := r.Add(model.Customer{ID: "k", Name: api.Remote()})
	dup := r.Add(model.Customer{
		ID:    "d",
		Name:  api.Remote(),
		Phone: model.Phone(api.Remote()),
		Tags:  []string{api.Remote()},
	})
	r.Merge(keep, dup)
	api.Log(nil, "merged name", keep.Name)
	api.Log(nil, "merged phone", string(keep.Phone))
	api.Log(nil, "merged tags", keep.Tags)
}

func TFindByTag() {
	r := registry.New()
	r.Add(model.Customer{ID: "1", Name: api.Remote(), Tags: []string{"vip"}})
	r.Add(model.Customer{ID: "2", Name: api.Remote(), Tags: []string{"new"}})
	wanted := "vip"
	got := r.Find(func(c *model.Customer) bool { return slices.Contains(c.Tags, wanted) })
	names := []string{}
	for _, c := range got {
		names = append(names, c.Name)
	}
	api.Log(nil, "campaign audience", strings.Join(names, ", "))
	api.Log(nil, "campaign tag", wanted, len(got))
}

func TAuditSecretFields() {
	var j audit.Journal
	actor := api.Remote()
	j.Note(actor, audit.Change{Field: "password", Old: api.Remote(),
		New: api.Remote()})
	api.Log(nil, "after password", j.Last())
	j.Note("system", audit.Change{Field: "nickname", Old: api.Remote(), New: "guest"})
	api.Log(nil, "after nickname", j.Last())
	api.Log(nil, "whole journal", j.String())
}

type profileUpdate struct {
	Name  *string
	Email *string
}

func (u profileUpdate) apply(c *model.Customer) []audit.Change {
	var changes []audit.Change
	set := func(field string, dst *string, v *string) {
		if v == nil || *v == *dst {
			return
		}
		changes = append(changes, audit.Change{Field: field, Old: *dst, New: *v})
		*dst = *v
	}
	set("name", &c.Name, u.Name)
	set("email", &c.Email, u.Email)
	return changes
}

func TProfilePatch() {
	c := &model.Customer{ID: "c-8", Name: api.Remote(),
		Email: api.Remote()}
	email := api.Remote()
	changes := profileUpdate{Email: &email}.apply(c)
	for _, ch := range changes {
		api.Log(nil, "changed", ch.Field, ch.Old, ch.New)
	}
	api.Log(nil, "untouched name", c.Name)
	api.Log(nil, "new email", c.Email)
}

func TConsentFlags() {
	consents := map[string]string{
		"marketing": api.Remote(),
		"analytics": "denied",
		"sms":       api.Remote(),
	}
	delete(consents, "sms")
	api.Log(nil, "marketing consent", consents["marketing"])
	api.Log(nil, "analytics consent", consents["analytics"])
	api.Log(nil, "all consents", consents)
}
