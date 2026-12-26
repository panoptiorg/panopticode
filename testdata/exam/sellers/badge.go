package sellers

import (
	"context"
	"errors"
	"fmt"

	"example.com/exam/api"
)

type badge struct {
	Title string
	City  string
}

func badgeOf(p Profile) badge {
	return badge{Title: p.Name, City: p.Address.City}
}

// TBadge shows the public part of a profile.
func TBadge() {
	p := Profile{
		ID:    "s-1",
		Name:  api.Remote(),
		INN:   api.Remote(),
		Email: api.Remote(),
		Address: Address{
			City:   api.Remote(),
			Street: api.Remote(),
		},
	}
	api.Log(context.Background(), "badge", badgeOf(p))
	api.Log(context.Background(), "address", p.Address)
}

// TChainFallsThrough uses the second registry when the first is down.
func TChainFallsThrough() {
	chain := Chain{
		DownRegistry{Host: api.Remote()},
		StaticRegistry{"s-2": {ID: "s-2", Name: api.Remote()}},
	}
	p, err := chain.Find(context.Background(), "s-2")
	api.Log(context.Background(), "lookup result", err)
	api.Log(context.Background(), "found", p)
	_, err = chain.Find(context.Background(), "s-3")
	api.Log(context.Background(), "not found", err)
}

// TDownHostInError leaks the registry host only when it is down.
func TDownHostInError() {
	down := DownRegistry{Host: api.Remote()}
	id := api.Remote()
	_, err := down.Find(context.Background(), id)
	code := "OK"
	if errors.Is(err, ErrUnavailable) {
		code = "UNAVAILABLE"
	}
	api.Log(context.Background(), "registry", "code", code)
	api.Log(context.Background(), "cause", err)
}

// TLookupErrorID reads the id from the typed error.
func TLookupErrorID() {
	reg := StaticRegistry{"known": {Name: api.Remote()}}
	_, err := reg.Find(context.Background(), api.Remote())
	var le *LookupError
	if errors.As(err, &le) {
		api.Log(context.Background(), "unknown id", le.ID)
		api.Log(context.Background(), "cause", le.Cause)
	}
}

// TRatingUpdate changes a profile held by pointer in a map.
func TRatingUpdate() {
	byID := map[string]*Profile{
		"a": {ID: "a", Name: "Alpha"},
		"b": {ID: "b", Name: "Beta"},
	}
	update(byID["a"], api.Remote())
	update(byID["b"], "b@example.com")
	byID["b"].INN = api.Remote()
	api.Log(context.Background(), "a", *byID["a"])
	api.Log(context.Background(), "b mail", byID["b"].Email)
}

func update(p *Profile, email string) {
	p.Email = email
}

// TCachedRegistry answers the second call from the cache.
func TCachedRegistry() {
	source := StaticRegistry{"c": {ID: "c", Name: api.Remote()}}
	cached := newCached(source)
	first, _ := cached.Find(context.Background(), "c")
	source["c"] = Profile{ID: "c", Name: api.Remote()}
	second, _ := cached.Find(context.Background(), "c")
	api.Log(context.Background(), "first", first.Name)
	api.Log(context.Background(), "second", second.Name)
	api.Log(context.Background(), "source now", source["c"].Name)
}

type cached struct {
	Registry
	seen map[string]Profile
}

func newCached(inner Registry) *cached {
	return &cached{Registry: inner, seen: map[string]Profile{}}
}

func (c *cached) Find(ctx context.Context, id string) (Profile, error) {
	if p, ok := c.seen[id]; ok {
		return p, nil
	}
	p, err := c.Registry.Find(ctx, id)
	if err != nil {
		return Profile{}, fmt.Errorf("cache fill: %w", err)
	}
	c.seen[id] = p
	return p, nil
}
