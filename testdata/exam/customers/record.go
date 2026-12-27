// Package customers keeps customer cards, their notes and merges duplicates.
package customers

import (
	"cmp"
	"fmt"
	"slices"
	"strings"
)

type Note struct {
	Author string
	Text   string
	Pinned bool
}

type Customer struct {
	ID    int
	Name  string
	Email string
	Phone string
	Tags  map[string]string
	Notes []Note
}

// Merge fills the empty fields of dst from src and joins tags and notes.
func Merge(dst, src Customer) Customer {
	out := dst
	out.Name = cmp.Or(dst.Name, src.Name)
	out.Email = cmp.Or(dst.Email, src.Email)
	out.Phone = cmp.Or(dst.Phone, src.Phone)
	out.Tags = map[string]string{}
	for k, v := range src.Tags {
		out.Tags[k] = v
	}
	for k, v := range dst.Tags {
		out.Tags[k] = v
	}
	out.Notes = slices.Concat(dst.Notes, src.Notes)
	return out
}

func (c *Customer) AddNote(author, text string) *Customer {
	c.Notes = append(c.Notes, Note{Author: author, Text: text})
	return c
}

func (c Customer) Pinned() []string {
	var out []string
	for _, n := range c.Notes {
		if n.Pinned {
			out = append(out, n.Text)
		}
	}
	return out
}

func (c Customer) Digest() string {
	var parts []string
	for _, n := range c.Notes {
		parts = append(parts, fmt.Sprintf("%s: %s", n.Author, n.Text))
	}
	return strings.Join(parts, " | ")
}
