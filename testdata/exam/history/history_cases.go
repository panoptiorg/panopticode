package history

import (
	"context"
	"slices"
	"strings"

	"example.com/exam/api"
)

func TDiffShowsOnlyChanged() {
	ctx := context.Background()
	old := &Profile{Name: api.Remote(),
		Phone: api.Remote()}
	cur := old.Clone()
	cur.Phone = api.Remote()
	for _, c := range Diff(old, cur) {
		api.Log(ctx, "change", c)
	}
	api.Log(ctx, "name stays", cur.Name)
}

func TCloneIsolatesNestedAddress() {
	ctx := context.Background()
	p := &Profile{Address: &Address{City: api.Remote(), Street: "main"}}
	c := p.Clone()
	c.Address.Street = api.Remote()
	api.Log(ctx, "original", *p.Address)
	api.Log(ctx, "copy", *c.Address)
}

func TShallowCopySharesPointer() {
	ctx := context.Background()
	p := Profile{Name: "n", Address: &Address{}, Tags: []string{"a"}}
	q := p
	q.Address.City = api.Remote()
	q.Tags[0] = api.Remote()
	q.Name = api.Remote()
	api.Log(ctx, "p address", *p.Address)
	api.Log(ctx, "p tags", p.Tags)
	api.Log(ctx, "p name", p.Name)
}

func TAttrDiffSortedByKey() {
	ctx := context.Background()
	old := &Profile{Attrs: map[string]string{"inn": api.Remote(), "kpp": "0"}}
	cur := old.Clone()
	cur.Attrs["kpp"] = api.Remote()
	changes := Diff(old, cur)
	api.Log(ctx, "count", len(changes))
	api.Log(ctx, "first", changes[0].String())
	api.Log(ctx, "untouched", cur.Attrs["inn"])
}

type snapshot struct {
	version int
	profile Profile
}

type store struct{ items []snapshot }

func (s *store) save(p *Profile) {
	s.items = append(s.items, snapshot{version: len(s.items) + 1, profile: *p.Clone()})
}

func (s *store) at(v int) Profile { return s.items[v-1].profile }

func TVersionedStore() {
	ctx := context.Background()
	s := &store{}
	p := &Profile{Name: api.Remote()}
	s.save(p)
	p.Name = api.Remote()
	p.Tags = append(p.Tags, "renamed")
	s.save(p)
	p.Name = "erased"
	api.Log(ctx, "v1", s.at(1).Name)
	api.Log(ctx, "v2", s.at(2))
	api.Log(ctx, "live", p.Name, p.Tags)
}

type command struct {
	undo func()
	desc string
}

func rename(p *Profile, to string) command {
	prev := p.Name
	p.Name = to
	return command{undo: func() { p.Name = prev }, desc: "renamed from " + prev}
}

func TUndoStackRestores() {
	ctx := context.Background()
	p := &Profile{Name: api.Remote()}
	var stack []command
	stack = append(stack, rename(p, api.Remote()))
	stack = append(stack, rename(p, api.Remote()))
	api.Log(ctx, "current", p.Name)
	stack[len(stack)-1].undo()
	api.Log(ctx, "after one undo", p.Name)
	api.Log(ctx, "oldest entry", stack[0].desc)
}

func TDedupTagsAfterMerge() {
	ctx := context.Background()
	a := []string{"vip", api.Remote()}
	b := []string{api.Remote(), "vip"}
	removed := api.Remote()
	all := append(append([]string{removed}, a...), b...)
	all = slices.DeleteFunc(all, func(s string) bool { return s == removed })
	slices.Sort(all)
	all = slices.Compact(all)
	api.Log(ctx, "tags", strings.Join(all, "|"))
}

func equalContacts(a, b *Profile) (bool, string) {
	if a.Phone != b.Phone {
		return false, b.Phone
	}
	return true, "same"
}

func TCompareContacts() {
	ctx := context.Background()
	phone := api.Remote()
	a := &Profile{Phone: phone, Name: api.Remote()}
	b := &Profile{Phone: phone, Name: api.Remote()}
	c := &Profile{Phone: api.Remote()}
	same, detail := equalContacts(a, b)
	api.Log(ctx, "a-b", same, detail)
	same, detail = equalContacts(a, c)
	api.Log(ctx, "a-c", same, detail)
}
