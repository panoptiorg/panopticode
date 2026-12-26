// Package tree is the document model: blocks, sections and visitors.
package tree

import "strings"

type Node interface {
	Accept(v Visitor)
}

type Visitor interface {
	Text(t *Text)
	Field(f *Field)
	Enter(s *Section)
	Leave(s *Section)
}

type Text struct{ Value string }

type Field struct {
	Name, Value string
	Secret      bool
}

type Section struct {
	Title    string
	Parent   *Section
	Children []Node
}

func (t *Text) Accept(v Visitor)  { v.Text(t) }
func (f *Field) Accept(v Visitor) { v.Field(f) }

func (s *Section) Accept(v Visitor) {
	v.Enter(s)
	for _, c := range s.Children {
		c.Accept(v)
	}
	v.Leave(s)
}

func (s *Section) Add(n Node) *Section {
	if sub, ok := n.(*Section); ok {
		sub.Parent = s
	}
	s.Children = append(s.Children, n)
	return s
}

// Path walks up to the root and joins the titles.
func (s *Section) Path() string {
	var parts []string
	for cur := s; cur != nil; cur = cur.Parent {
		parts = append([]string{cur.Title}, parts...)
	}
	return strings.Join(parts, " / ")
}

// Walk yields every node below s in document order.
func (s *Section) Walk() func(yield func(Node) bool) {
	return func(yield func(Node) bool) {
		s.walk(yield)
	}
}

func (s *Section) walk(yield func(Node) bool) bool {
	for _, c := range s.Children {
		if !yield(c) {
			return false
		}
		if sub, ok := c.(*Section); ok && !sub.walk(yield) {
			return false
		}
	}
	return true
}
