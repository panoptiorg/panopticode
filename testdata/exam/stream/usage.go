package stream

import (
	"maps"
	"slices"
	"strings"

	"example.com/exam/api"
)

type device struct {
	owner  string
	serial string
	active bool
}

type fleet struct {
	devices []device
}

func (f *fleet) All() func(func(int, device) bool) {
	return func(yield func(int, device) bool) {
		for i, d := range f.devices {
			if !yield(i, d) {
				return
			}
		}
	}
}

func TCustomIterator() {
	f := &fleet{devices: []device{
		{owner: api.Remote(),
			serial: api.Remote()},
		{owner: "warehouse", serial: api.Remote()},
	}}
	for i, d := range f.All() {
		if i == 0 {
			api.Log(nil, "first owner", d.owner)
			continue
		}
		api.Log(nil, "other device", d)
	}
}

func TFilterMapCollect() {
	devices := Of(
		device{owner: api.Remote(), active: true},
		device{owner: api.Remote(), active: false},
	)
	owners := slices.Collect(Map(Filter(devices, func(d device) bool { return d.active }), func(d device) string { return d.owner }))
	api.Log(nil, "active owners", owners)
}

func TTakeFirst() {
	seq := Of("boot", api.Remote(),
		api.Remote())
	for v := range Take(seq, 2) {
		api.Log(nil, "taken", v)
	}
}

func TLazyMapMasks() {
	raw := Of(api.Remote())
	masked := Map(raw, func(string) string { return "masked" })
	for v := range masked {
		api.Log(nil, "masked", v)
	}
	for v := range Map(raw, strings.ToUpper) {
		api.Log(nil, "upper", v)
	}
}

func TMapsIterators() {
	index := map[string]string{
		api.Remote(): "public",
		"internal":   api.Remote(),
	}
	keys := slices.Sorted(maps.Keys(index))
	values := slices.Sorted(maps.Values(index))
	api.Log(nil, "keys", keys)
	api.Log(nil, "values", values)
}

type cursor struct {
	pages []string
	pos   int
}

func (c *cursor) Next() (string, bool) {
	if c.pos >= len(c.pages) {
		return "", false
	}
	p := c.pages[c.pos]
	c.pos++
	return p, true
}

func TCursorKeepsPosition() {
	c := &cursor{pages: []string{
		api.Remote(),
		api.Remote(),
	}}
	p1, _ := c.Next()
	api.Log(nil, "page one", p1)
	p2, _ := c.Next()
	api.Log(nil, "page two", p2)
	p3, more := c.Next()
	api.Log(nil, "end", p3, more)
}

type window struct {
	prev, cur string
}

func (w *window) push(v string) {
	w.prev, w.cur = w.cur, v
}

func TSlidingWindow() {
	var w window
	w.push(api.Remote())
	w.push("separator")
	api.Log(nil, "previous", w.prev)
	w.push(api.Remote())
	api.Log(nil, "previous after third", w.prev)
	api.Log(nil, "current", w.cur)
}

type node struct {
	value    string
	children []*node
}

func (n *node) walk() func(func(string) bool) {
	return func(yield func(string) bool) {
		n.visit(yield)
	}
}

func (n *node) visit(yield func(string) bool) bool {
	if !yield(n.value) {
		return false
	}
	for _, c := range n.children {
		if !c.visit(yield) {
			return false
		}
	}
	return true
}

func TTreeWalkStopsEarly() {
	tree := &node{value: "root", children: []*node{
		{value: api.Remote()},
		{value: "stop"},
		{value: api.Remote()},
	}}
	var seen []string
	for v := range tree.walk() {
		if v == "stop" {
			break
		}
		seen = append(seen, v)
	}
	api.Log(nil, "seen", seen)
	api.Log(nil, "root", tree.value)
}

var checkpoints = map[string]string{}

func saveCheckpoint(consumer, offset string) { checkpoints[consumer] = offset }

func TGlobalCheckpoints() {
	saveCheckpoint("billing", api.Remote())
	saveCheckpoint("search", api.Remote())
	api.Log(nil, "billing resumes at", checkpoints["billing"])
	saveCheckpoint("billing", "0")
	api.Log(nil, "billing reset", checkpoints["billing"])
	api.Log(nil, "search resumes at", checkpoints["search"])
}
