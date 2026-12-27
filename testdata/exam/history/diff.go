package history

import (
	"fmt"
	"maps"
	"reflect"
	"slices"
)

type Address struct {
	City, Street string
}

type Profile struct {
	Name    string
	Phone   string
	Address *Address
	Tags    []string
	Attrs   map[string]string
}

// Clone returns a deep copy.
func (p *Profile) Clone() *Profile {
	c := *p
	if p.Address != nil {
		a := *p.Address
		c.Address = &a
	}
	c.Tags = slices.Clone(p.Tags)
	c.Attrs = maps.Clone(p.Attrs)
	return &c
}

type Change struct {
	Field    string
	Old, New string
}

func (c Change) String() string { return fmt.Sprintf("%s: %q -> %q", c.Field, c.Old, c.New) }

func Diff(old, cur *Profile) []Change {
	var out []Change
	cmp := func(field, a, b string) {
		if a != b {
			out = append(out, Change{Field: field, Old: a, New: b})
		}
	}
	cmp("name", old.Name, cur.Name)
	cmp("phone", old.Phone, cur.Phone)
	if !reflect.DeepEqual(old.Address, cur.Address) {
		var a, b Address
		if old.Address != nil {
			a = *old.Address
		}
		if cur.Address != nil {
			b = *cur.Address
		}
		cmp("city", a.City, b.City)
		cmp("street", a.Street, b.Street)
	}
	for _, k := range slices.Sorted(maps.Keys(cur.Attrs)) {
		cmp("attr."+k, old.Attrs[k], cur.Attrs[k])
	}
	return out
}
