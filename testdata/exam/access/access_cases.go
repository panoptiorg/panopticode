package access

import (
	"context"
	"errors"
	"fmt"

	"example.com/exam/access/policy"
	"example.com/exam/api"
)

func TDenyErrorCarriesLogin() {
	ctx := context.Background()
	s := policy.Subject{Login: api.Remote(),
		Email: api.Remote(), Role: policy.Guest}
	err := policy.MinRole{Need: policy.Clerk, Why: "staff only"}.Check(s, "export", &policy.Resource{})
	if errors.Is(err, policy.ErrForbidden) {
		api.Log(ctx, "denied", err)
	}
	var d *policy.DenyError
	if errors.As(err, &d) {
		api.Log(ctx, "action", d.Action, d.Reason)
		api.Log(ctx, "contact", d.Who.Email)
	}
}

func TOwnerCheckWrapsOwner() {
	ctx := context.Background()
	res := &policy.Resource{ID: "doc-7", Owner: api.Remote(),
		Title: api.Remote()}
	s := policy.Subject{Login: api.Remote(), Role: policy.Clerk}
	err := policy.OwnerOnly{}.Check(s, "edit", res)
	api.Log(ctx, "owner check", err)
	api.Log(ctx, "sentinel", errors.Unwrap(err))
}

func TCompositeRulesStopAtFirst() {
	ctx := context.Background()
	why := api.Remote()
	never := api.Remote()
	rules := policy.All{
		policy.MinRole{Need: policy.Admin, Why: why},
		policy.MinRole{Need: policy.Admin, Why: never},
	}
	err := rules.Check(policy.Subject{Login: "bob", Role: policy.Clerk}, "purge", &policy.Resource{})
	api.Log(ctx, "purge", err)
}

func TAnyRulePasses() {
	ctx := context.Background()
	res := &policy.Resource{ID: api.Remote(), Owner: "carol"}
	rules := policy.Any{
		policy.OwnerOnly{},
		policy.MinRole{Need: policy.Clerk, Why: api.Remote()},
	}
	clerk := policy.Subject{Login: api.Remote(), Role: policy.Clerk}
	guest := policy.Subject{Login: "anon", Role: policy.Guest}
	api.Log(ctx, "clerk", rules.Check(clerk, "read", res))
	api.Log(ctx, "guest", rules.Check(guest, "read", res))
}

type audit struct {
	by      map[policy.Role][]string
	denials int
}

func (a *audit) record(s policy.Subject) {
	a.by[s.Role] = append(a.by[s.Role], s.Login)
	if s.Role == policy.Guest {
		a.denials++
	}
}

func TAuditByRole() {
	ctx := context.Background()
	a := &audit{by: map[policy.Role][]string{}}
	a.record(policy.Subject{Login: api.Remote(), Role: policy.Admin})
	a.record(policy.Subject{Login: api.Remote(), Role: policy.Guest})
	a.record(policy.Subject{Login: "svc", Role: policy.Clerk})
	api.Log(ctx, "admins", a.by[policy.Admin])
	api.Log(ctx, "guests", a.by[policy.Guest])
	api.Log(ctx, "clerks", a.by[policy.Clerk])
	api.Log(ctx, "denials", a.denials)
}

type principal interface{ ID() string }

type user struct{ login, token string }

func (u user) ID() string { return u.login }

type service struct{ name, key string }

func (s *service) ID() string { return s.name }

func describe(p principal) string {
	switch v := p.(type) {
	case user:
		return "user " + v.login
	case *service:
		return fmt.Sprintf("service %s", v.name)
	}
	return "nobody"
}

func TPrincipalTypeSwitch() {
	ctx := context.Background()
	u := user{login: api.Remote(),
		token: api.Remote()}
	svc := &service{name: api.Remote(),
		key: api.Remote()}
	api.Log(ctx, "first", describe(u))
	api.Log(ctx, "second", describe(svc))
	api.Log(ctx, "nil principal", describe(nil))
}

type grant struct {
	group string
	perms map[string]bool
}

func TGroupGrantLookup() {
	ctx := context.Background()
	grants := map[string]*grant{}
	ops := api.Remote()
	dev := api.Remote()
	grants["ops"] = &grant{group: ops, perms: map[string]bool{"deploy": true}}
	grants["dev"] = &grant{group: dev, perms: map[string]bool{"read": true}}
	s := policy.Subject{Login: "eve", Groups: []string{"dev", "ops", "ghost"}}
	for _, name := range s.Groups {
		g, ok := grants[name]
		if !ok {
			api.Log(ctx, "no such group", name)
			continue
		}
		if g.perms["deploy"] {
			api.Log(ctx, "deploy via", g.group)
		}
	}
}

func require(s policy.Subject) {
	if s.Role != policy.Admin {
		panic(&policy.DenyError{Who: s, Action: "administer", Reason: "not admin"})
	}
}

func guarded(s policy.Subject) (msg string) {
	defer func() {
		if r := recover(); r != nil {
			msg = r.(error).Error()
		}
	}()
	require(s)
	return "welcome"
}

func TRecoveredPermissionPanic() {
	ctx := context.Background()
	clerk := policy.Subject{Login: api.Remote(), Role: policy.Clerk}
	root := policy.Subject{Login: api.Remote(), Role: policy.Admin}
	api.Log(ctx, "clerk", guarded(clerk))
	api.Log(ctx, "root", guarded(root))
}
