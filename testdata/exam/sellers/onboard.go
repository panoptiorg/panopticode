package sellers

import (
	"context"
	"strings"

	"example.com/exam/api"
)

type application struct {
	Profile
	Documents []string
	Reviewer  string
}

type step func(*application) string

func normalizeName(a *application) string {
	a.Name = strings.TrimSpace(a.Name)
	return "name"
}

func assignReviewer(who string) step {
	return func(a *application) string {
		a.Reviewer = who
		return "reviewer"
	}
}

func scrubTaxID(a *application) string {
	a.INN = "hidden"
	return "scrub"
}

// TOnboardingPipeline runs steps over an application.
func TOnboardingPipeline() {
	a := &application{
		Profile: Profile{
			Name: api.Remote(),
			INN:  api.Remote(),
		},
		Documents: []string{api.Remote()},
	}
	var done []string
	for _, s := range []step{normalizeName, assignReviewer(api.Remote()), scrubTaxID} {
		done = append(done, s(a))
	}
	api.Log(context.Background(), "steps", done)
	api.Log(context.Background(), "application", *a)
	api.Log(context.Background(), "tax id", a.INN)
}

// TPromotedFields reads embedded fields of an application.
func TPromotedFields() {
	var a application
	a.Email = api.Remote()
	a.Address.City = api.Remote()
	a.Reviewer = "auto"
	contact := a.Profile
	contact.Email = "noreply@example.com"
	api.Log(context.Background(), "city", a.City())
	api.Log(context.Background(), "contact mail", contact.Email)
	api.Log(context.Background(), "original mail", a.Email)
}

// City is the legal city of the seller.
func (p Profile) City() string { return p.Address.City }
