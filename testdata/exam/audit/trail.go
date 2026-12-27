// Package audit records who changed what.
package audit

import (
	"encoding/json"
	"fmt"
	"reflect"
	"slices"
	"sort"
	"strings"
)

type Change struct {
	Field string `json:"field"`
	Old   string `json:"old"`
	New   string `json:"new"`
}

type Entry struct {
	Actor   string   `json:"actor"`
	Object  string   `json:"object"`
	Changes []Change `json:"changes"`
}

type Trail struct{ entries []Entry }

func (t *Trail) Record(e Entry) { t.entries = append(t.entries, e) }

func (t *Trail) ByActor(actor string) []Entry {
	return slices.DeleteFunc(slices.Clone(t.entries), func(e Entry) bool { return e.Actor != actor })
}

func (t *Trail) Last() Entry { return t.entries[len(t.entries)-1] }

type Profile struct {
	Email string
	Phone string
	City  string
}

// Diff lists the fields that differ.
func Diff(before, after Profile) []Change {
	var out []Change
	b, a := reflect.ValueOf(before), reflect.ValueOf(after)
	for i := 0; i < b.NumField(); i++ {
		if b.Field(i).String() == a.Field(i).String() {
			continue
		}
		out = append(out, Change{Field: b.Type().Field(i).Name, Old: b.Field(i).String(), New: a.Field(i).String()})
	}
	return out
}

func render(e Entry) string {
	var sb strings.Builder
	fmt.Fprintf(&sb, "%s changed %s:", e.Actor, e.Object)
	for _, c := range e.Changes {
		fmt.Fprintf(&sb, " %s %s=>%s;", c.Field, c.Old, c.New)
	}
	return sb.String()
}

func asJSON(v any) string {
	b, err := json.Marshal(v)
	if err != nil {
		return err.Error()
	}
	return string(b)
}

func fieldNames(cs []Change) []string {
	names := make([]string, 0, len(cs))
	for _, c := range cs {
		names = append(names, c.Field)
	}
	sort.Strings(names)
	return names
}

func mask(cs []Change, secret ...string) []Change {
	out := make([]Change, len(cs))
	for i, c := range cs {
		if slices.Contains(secret, c.Field) {
			c.Old, c.New = "***", "***"
		}
		out[i] = c
	}
	return out
}
