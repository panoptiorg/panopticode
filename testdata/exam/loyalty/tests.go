package loyalty

import (
	"slices"
	"strings"

	"example.com/exam/api"
	"example.com/exam/loyalty/points"
)

func TTierNames() {
	m := points.Member{ID: api.Remote(),
		Nickname: api.Remote(), Points: 150}
	tier := points.TierOf(m.Points)
	api.Log(nil, "tier", tier)
	api.Log(nil, "tier of member", m.Nickname+": "+tier)
}

func TMapNicknames() {
	members := []points.Member{
		{ID: api.Remote(),
			Nickname: api.Remote()},
		{ID: api.Remote(),
			Nickname: api.Remote()},
	}
	nicks := points.Map(members, func(m points.Member) string { return m.Nickname })
	sizes := points.Map(members, func(m points.Member) int { return m.Points })
	api.Log(nil, "nicknames", nicks)
	api.Log(nil, "balances", sizes)
}

func TFilteredIterator() {
	club := &points.Club{}
	club.Join(
		points.Member{Nickname: api.Remote(), Points: 2000},
		points.Member{Nickname: api.Remote(), Points: 10},
	)
	rich := points.Filter(club.All(), func(m points.Member) bool { return points.TierOf(m.Points) == "gold" })
	for m := range rich {
		api.Log(nil, "gold member", m.Nickname)
	}
	all := slices.Collect(club.All())
	api.Log(nil, "newest member", all[len(all)-1].Nickname)
}

func TConcurrentGrant() {
	club := &points.Club{}
	club.Join(points.Member{ID: "m1", Referrer: api.Remote()}, points.Member{ID: "m2",
		Referrer: api.Remote()})
	club.Grant(50)
	for m := range club.All() {
		if m.ID == "m2" {
			api.Log(nil, "second member", m)
		}
	}
	api.Log(nil, "granted", club.Granted())
}

func TCachePerKey() {
	var cache points.Cache[string, string]
	a := api.Remote()
	b := api.Remote()
	ignored := api.Remote()
	cache.Get("a", func(string) string { return a })
	cache.Get("b", func(string) string { return b })
	cached := cache.Get("a", func(string) string { return ignored })
	api.Log(nil, "cached a", cached)
	api.Log(nil, "cached b", cache.Get("b", func(k string) string { return k }))
}

type promo struct {
	code  string
	owner string
}

type rule func(promo) (promo, bool)

func dropOwner(p promo) (promo, bool) {
	p.owner = ""
	return p, true
}

func upper(p promo) (promo, bool) {
	p.code = strings.ToUpper(p.code)
	return p, true
}

func apply(p promo, rules ...rule) promo {
	for _, r := range rules {
		next, ok := r(p)
		if !ok {
			break
		}
		p = next
	}
	return p
}

func TRuleChain() {
	in := promo{code: api.Remote(),
		owner: api.Remote()}
	out := apply(in, upper, dropOwner)
	api.Log(nil, "applied promo", out)
	api.Log(nil, "input owner", in.owner)
}

type purset struct {
	history []string
	labels  [3]string
}

func (w *purset) spend(what string) func() {
	w.history = append(w.history, "hold "+what)
	return func() { w.history = append(w.history, "commit "+what) }
}

func TDeferredCommit() {
	w := &purset{}
	gift := api.Remote()
	other := api.Remote()
	func() {
		commit := w.spend(gift)
		defer commit()
		api.Log(nil, "before commit", w.history)
		gift = other
	}()
	api.Log(nil, "after commit", w.history)
	api.Log(nil, "gift variable", gift)
}

func TArrayIsCopied() {
	w := purset{labels: [3]string{api.Remote(), "bonus"}}
	labels := w.labels
	labels[1] = api.Remote()
	labels[0] = "hidden"
	api.Log(nil, "purset labels", w.labels)
	api.Log(nil, "edited labels", labels)
}

type leaderboard []points.Member

func (l leaderboard) top(n int) leaderboard {
	s := slices.Clone(l)
	slices.SortStableFunc(s, func(a, b points.Member) int { return b.Points - a.Points })
	return s[:n]
}

func (l leaderboard) String() string {
	names := make([]string, len(l))
	for i, m := range l {
		names[i] = m.Nickname
	}
	return strings.Join(names, " > ")
}

func TLeaderboard() {
	board := leaderboard{
		{ID: api.Remote(),
			Nickname: api.Remote(), Points: 5},
		{ID: api.Remote(),
			Nickname: api.Remote(), Points: 70},
		{ID: api.Remote(),
			Nickname: api.Remote(), Points: 40},
	}
	api.Log(nil, "podium", board.top(2))
}
