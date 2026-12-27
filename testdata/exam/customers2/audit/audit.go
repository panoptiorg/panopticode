// Package audit records who changed which field.
package audit

import (
	"fmt"
	"strings"
)

type Change struct {
	Field string
	Old   string
	New   string
}

type Journal struct {
	lines []string
}

// Note keeps the values of harmless fields and only the names of secret ones.
func (j *Journal) Note(actor string, changes ...Change) {
	for _, c := range changes {
		switch c.Field {
		case "password", "passport":
			j.lines = append(j.lines, fmt.Sprintf("%s changed %s", actor, c.Field))
		default:
			j.lines = append(j.lines, fmt.Sprintf("%s changed %s from %q to %q", actor, c.Field, c.Old, c.New))
		}
	}
}

func (j *Journal) Last() string {
	if len(j.lines) == 0 {
		return ""
	}
	return j.lines[len(j.lines)-1]
}

func (j *Journal) String() string { return strings.Join(j.lines, "\n") }
