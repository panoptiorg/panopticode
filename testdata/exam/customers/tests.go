package customers

import (
	"encoding/json"
	"slices"
	"strings"

	"example.com/exam/api"
)

func TMergePrefersTarget() {
	dst := Customer{ID: 1, Name: "Mr " + api.Remote()}
	src := Customer{ID: 2, Name: api.Remote(),
		Email: api.Remote()}
	m := Merge(dst, src)
	api.Log(nil, "name", m.Name)
	api.Log(nil, "email", m.Email)
	api.Log(nil, "phone", m.Phone)
}

func TMergeTagConflicts() {
	a := Customer{Tags: map[string]string{"segment": api.Remote()}}
	b := Customer{Tags: map[string]string{"segment": api.Remote(),
		"region": api.Remote()}}
	m := Merge(a, b)
	api.Log(nil, "segment", m.Tags["segment"])
	api.Log(nil, "region", m.Tags["region"])
}

func TNotesDigestAndPinned() {
	c := &Customer{}
	c.AddNote("op1", api.Remote()).AddNote("op2",
		api.Remote())
	c.Notes[1].Pinned = true
	api.Log(nil, "pinned", c.Pinned())
	api.Log(nil, "digest", c.Digest())
}

func TMergeDoesNotTouchSources() {
	a := Customer{Notes: []Note{{Author: "x", Text: api.Remote()}}}
	b := Customer{Notes: []Note{{Author: "y", Text: api.Remote()}}}
	m := Merge(a, b)
	api.Log(nil, "a", a.Digest())
	api.Log(nil, "b", b.Digest())
	api.Log(nil, "merged", m.Digest())
}

type contact struct {
	Email    string `json:"email"`
	Phone    string `json:"phone"`
	Internal string `json:"-"`
}

func TImportedFromJSONDocument() {
	raw, err := json.Marshal(contact{Email: api.Remote(), Phone: "555",
		Internal: api.Remote()})
	if err != nil {
		return
	}
	var c contact
	if err := json.Unmarshal(raw, &c); err != nil {
		return
	}
	api.Log(nil, "email", c.Email)
	api.Log(nil, "phone", c.Phone)
	api.Log(nil, "internal", c.Internal)
}

func TRepositoryByID() {
	repo := map[int]*Customer{}
	for i, name := range []string{api.Remote(), "walk-in"} {
		repo[i] = &Customer{ID: i, Name: name}
	}
	repo[1].Phone = api.Remote()
	api.Log(nil, "zero", *repo[0])
	api.Log(nil, "one name", repo[1].Name)
	api.Log(nil, "one phone", repo[1].Phone)
}

func anonymise(c *Customer) {
	c.Name = "removed"
	c.Email = ""
}

func TErasureRequest() {
	c := Customer{Name: api.Remote(),
		Email: api.Remote(),
		Phone: api.Remote()}
	before := c.Name
	anonymise(&c)
	api.Log(nil, "erased", c)
	api.Log(nil, "audit copy", before)
}

func TDuplicatesFoundByEmail() {
	list := []Customer{
		{ID: 1, Email: "A@x", Name: api.Remote()},
		{ID: 2, Email: "b@x", Name: api.Remote()},
		{ID: 3, Email: "a@x", Name: api.Remote()},
	}
	groups := map[string][]string{}
	for _, c := range list {
		key := strings.ToLower(c.Email)
		groups[key] = append(groups[key], c.Name)
	}
	api.Log(nil, "a", groups["a@x"])
	api.Log(nil, "b", groups["b@x"])
}

func TNotesSortedByAuthor() {
	notes := []Note{
		{Author: "zoe", Text: api.Remote()},
		{Author: "amy", Text: api.Remote()},
	}
	slices.SortFunc(notes, func(a, b Note) int { return strings.Compare(a.Author, b.Author) })
	api.Log(nil, "first by author", notes[0].Text)
	i := slices.IndexFunc(notes, func(n Note) bool { return n.Author == "zoe" })
	api.Log(nil, "zoe", notes[i])
}

func TWelcomeViewOmitsPhone() {
	c := Customer{Name: api.Remote(),
		Phone: api.Remote()}
	view := struct {
		Title string
		Count int
	}{Title: "Welcome, " + c.Name, Count: len(c.Notes)}
	api.Log(nil, "view", view)
}
