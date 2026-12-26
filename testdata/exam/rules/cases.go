package rules

import (
	"strings"

	"example.com/exam/api"
	"example.com/exam/rules/flags"
	"example.com/exam/rules/valid"
)

type signup struct {
	Plan     string
	Password string
	Email    string
}

var signupRules = valid.Every(
	valid.Field("plan", func(s signup) string { return s.Plan }, valid.OneOf("free", "pro")),
	valid.Field("password", func(s signup) string { return s.Password }, valid.Forbidden("must be set by link")),
)

func TEchoedAndHidden() {
	in := signup{
		Plan:     api.Remote(),
		Password: api.Remote(),
		Email:    api.Remote(),
	}
	if err := signupRules(in); err != nil {
		api.Log(nil, "signup rejected", err)
	}
	api.Log(nil, "signup plan known", signupRules(signup{Plan: "pro"}))
}

func TFirstViolationOnly() {
	rule := valid.All(
		valid.Field("country", func(a [2]string) string { return a[0] }, valid.Required, valid.OneOf("nl")),
		valid.Field("city", func(a [2]string) string { return a[1] }, valid.OneOf("delft")),
	)
	city := api.Remote()
	err := rule([2]string{"be", city})
	api.Log(nil, "foreign address", err)
	typed := api.Remote()
	err = rule([2]string{"nl", typed})
	api.Log(nil, "home address", err)
}

func TNormalisePipeline() {
	clean := valid.Pipe(strings.TrimSpace, strings.ToLower)
	hide := valid.Pipe(clean, func(string) string { return "hidden" })
	email := api.Remote()
	phone := api.Remote()
	api.Log(nil, "email", clean("  "+email+" "))
	api.Log(nil, "phone", hide(phone))
}

func TFlagChoosesMask() {
	f := flags.New(flags.Bool("mask.card", true), flags.Bool("mask.name", false))
	card := api.Remote()
	name := api.Remote()
	if f.Enabled("mask.card") {
		card = "**** ****"
	}
	if f.Enabled("mask.name") {
		name = "someone"
	}
	api.Log(nil, "card", card)
	api.Log(nil, "holder", name)
}

func TTenantSwitch() {
	f := flags.New(
		flags.Bool("debug.payload", false),
		flags.Tenant("sandbox", "debug.payload", true),
	)
	handle := func(tenant, payload string) {
		if f.EnabledFor(tenant, "debug.payload") {
			api.Log(nil, "payload", tenant, payload)
			return
		}
		api.Log(nil, "handled", tenant)
	}
	handle("sandbox", api.Remote())
	handle("bank", api.Remote())
}

type renderer interface{ render(string) string }

type verbose struct{}

func (verbose) render(s string) string { return "value=" + s }

type terse struct{}

func (terse) render(string) string { return "value=?" }

var renderers = map[string]renderer{"verbose": verbose{}, "terse": terse{}}

func TVariantRenderer() {
	f := flags.New(flags.Variant("audit.format", "terse"))
	audit := renderers[f.VariantOr("audit.format", "verbose")]
	support := renderers[f.VariantOr("support.format", "verbose")]
	account := api.Remote()
	ticket := api.Remote()
	api.Log(nil, "audit", audit.render(account))
	api.Log(nil, "support", support.render(ticket))
}

func TChooseEndpoint() {
	f := flags.New(flags.Bool("v2", true))
	legacy := api.Remote()
	modern := api.Remote()
	target := flags.Choose(f.Enabled("v2"), modern, legacy)
	api.Log(nil, "target", target)
	shadow := flags.Choose(f.Enabled("shadow"), target, "disabled")
	api.Log(nil, "shadow", shadow)
}

func TCrossFieldRule() {
	type transfer struct{ From, To, Comment string }
	distinct := valid.Rule[transfer](func(t transfer) error {
		if t.From == t.To {
			return valid.Violation{Field: "to", Reason: "same as " + t.From}
		}
		return nil
	})
	acc := api.Remote()
	note := api.Remote()
	api.Log(nil, "self transfer", distinct(transfer{From: acc, To: acc, Comment: note}))
}
