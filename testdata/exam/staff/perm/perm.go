// Package perm holds roles and what each of them may see.
package perm

import "maps"

type Perm uint8

const (
	ReadBasic Perm = 1 << iota
	ReadContacts
	ReadSalary
)

type Role struct {
	Name  string
	Perms Perm
}

var (
	Guest   = Role{Name: "guest", Perms: ReadBasic}
	Manager = Role{Name: "manager", Perms: ReadBasic | ReadContacts}
	HR      = Role{Name: "hr", Perms: ReadBasic | ReadContacts | ReadSalary}
)

func (r Role) Can(p Perm) bool { return r.Perms&p != 0 }

type Grants map[string]string

// With returns a copy with one more grant.
func (g Grants) With(k, v string) Grants {
	out := maps.Clone(g)
	if out == nil {
		out = Grants{}
	}
	out[k] = v
	return out
}
