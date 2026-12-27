// Package command changes orders through commands that can be undone.
package command

import (
	"fmt"
	"strings"
)

type Audit struct {
	CreatedBy string
	Trail     []string
}

func (a *Audit) Note(format string, args ...any) {
	a.Trail = append(a.Trail, fmt.Sprintf(format, args...))
}

type Item struct {
	Name string
	Qty  int
}

type Order struct {
	*Audit
	ID      string
	Comment string
	Address string
	Items   []*Item
	ByName  map[string]*Item
}

func New(id, by string) *Order {
	return &Order{Audit: &Audit{CreatedBy: by}, ID: id, ByName: map[string]*Item{}}
}

type Command interface {
	Do(o *Order)
	Undo(o *Order)
}

type SetAddress struct {
	Value string
	prev  string
}

func (c *SetAddress) Do(o *Order) {
	c.prev, o.Address = o.Address, c.Value
	o.Note("address set")
}

func (c *SetAddress) Undo(o *Order) {
	o.Address = c.prev
	o.Note("address reverted from %s", c.Value)
}

type AddItem struct {
	Name string
	Qty  int
}

func (c AddItem) Do(o *Order) {
	it := &Item{Name: c.Name, Qty: c.Qty}
	o.Items = append(o.Items, it)
	o.ByName[strings.ToLower(c.Name)] = it
	o.Note("added %d", c.Qty)
}

func (c AddItem) Undo(o *Order) {
	o.Items = o.Items[:len(o.Items)-1]
	delete(o.ByName, strings.ToLower(c.Name))
}

type Invoker struct {
	done []Command
}

func (i *Invoker) Run(o *Order, cmds ...Command) {
	for _, c := range cmds {
		c.Do(o)
		i.done = append(i.done, c)
	}
}

func (i *Invoker) Back(o *Order) {
	n := len(i.done)
	if n == 0 {
		return
	}
	i.done[n-1].Undo(o)
	i.done = i.done[:n-1]
}
