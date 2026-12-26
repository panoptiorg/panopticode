package fp

import (
	"context"
	"fmt"
	"strings"

	"example.com/exam/api"
	"example.com/exam/fp/fn"
)

type user struct {
	ID    string
	Email string
	Team  string
	Admin bool
}

func TMapProjectsField() {
	ctx := context.Background()
	users := []user{{ID: "1", Email: api.Remote()}, {ID: "2", Email: "ops@example.com"}}
	ids := fn.Map(users, func(u user) string { return u.ID })
	emails := fn.Map(users, func(u user) string { return u.Email })
	api.Log(ctx, "ids", ids)
	api.Log(ctx, "emails", strings.Join(emails, ","))
}

func TFilterByFlag() {
	ctx := context.Background()
	users := []user{
		{ID: api.Remote(), Admin: true},
		{ID: "guest", Admin: false},
	}
	admins := fn.Filter(users, func(u user) bool { return u.Admin })
	others := fn.Filter(users, func(u user) bool { return !u.Admin })
	api.Log(ctx, "admins", admins)
	api.Log(ctx, "others", others)
}

func TReduceSummary() {
	ctx := context.Background()
	users := []user{
		{
			ID:    "1",
			Team:  api.Remote(),
			Email: api.Remote(),
		},
	}
	teams := fn.Reduce(users, "", func(acc string, u user) string { return acc + "/" + u.Team })
	count := fn.Reduce(users, 0, func(n int, _ user) int { return n + 1 })
	api.Log(ctx, "teams", teams)
	api.Log(ctx, "count", count)
}

type patch struct {
	Name  *string
	Phone *string
	City  *string
}

func TPointerPatch() {
	ctx := context.Background()
	p := patch{
		Name:  fn.Ptr(api.Remote()),
		Phone: fn.Ptr(api.Remote()),
	}
	api.Log(ctx, "name", fn.Deref(p.Name, "-"))
	api.Log(ctx, "city", fn.Deref(p.City, "unknown"))
}

func TOptionalValues() {
	ctx := context.Background()
	nick := fn.Some(api.Remote())
	bio := fn.None[string]()
	secret := api.Remote()
	api.Log(ctx, "nick", nick.OrElse("anon"))
	api.Log(ctx, "bio", bio.OrElse("empty"))
	v, ok := fn.Some(secret).Get()
	api.Log(ctx, "secret present", ok)
	api.Log(ctx, "secret", v)
}

func TResultPipeline() {
	ctx := context.Background()
	raw := api.Remote()
	parsed := fn.Try(func() (string, error) { return strings.TrimSpace(raw), nil })
	sized := fn.Then(parsed, func(s string) (int, error) {
		if s == "" {
			return 0, nil
		}
		return 1, nil
	})
	failed := fn.Then(parsed, func(s string) (string, error) {
		return "", fmt.Errorf("unsupported value %q", s)
	})
	api.Log(ctx, "parsed", parsed.Value)
	api.Log(ctx, "sized", sized)
	api.Log(ctx, "failed", failed.Err)
	api.Log(ctx, "failed value", failed.Value)
}

func TFirstOfEmpty() {
	ctx := context.Background()
	pending := []string{}
	done := []string{api.Remote()}
	owner := api.Remote()
	p, err := fn.First(pending)
	api.Log(ctx, "pending", p, err, owner != "")
	d, _ := fn.First(done)
	api.Log(ctx, "done", d)
}

func TGroupByTeam() {
	ctx := context.Background()
	users := []user{
		{Team: "red", Email: api.Remote()},
		{Team: "blue", Email: api.Remote()},
	}
	byTeam := fn.GroupBy(users, func(u user) string { return u.Team })
	api.Log(ctx, "teams", fn.SortedKeys(byTeam))
	api.Log(ctx, "red", byTeam["red"])
}

func TZipNamesWithKeys() {
	ctx := context.Background()
	names := []string{api.Remote(), "backup"}
	keys := []string{
		api.Remote(),
		api.Remote(),
	}
	pairs := fn.Zip(names, keys)
	lefts := fn.Map(pairs, func(p fn.Pair[string, string]) string { return p.Left })
	api.Log(ctx, "names", lefts)
	for _, p := range pairs {
		api.Log(ctx, "pair", p.Right)
	}
}

type money struct{ Cur, Note string }

func (m money) String() string { return m.Cur }

func TMapWithStringers() {
	ctx := context.Background()
	list := []money{{
		Cur:  api.Remote(),
		Note: api.Remote(),
	}}
	labels := fn.Map(list, money.String)
	notes := fn.Map(list, func(m money) fmt.Stringer { return m })
	api.Log(ctx, "labels", labels)
	api.Log(ctx, "as stringer", notes[0].String())
}
