// Package export builds the objects that other teams receive.
package export

import (
	"encoding/json"
	"fmt"
)

type Source struct {
	Dept     string
	Manager  string
	Budget   string
	Comments []string
}

type Public struct {
	Dept    string `json:"dept"`
	Contact string `json:"contact"`
}

type Finance struct {
	Public
	Budget string `json:"budget"`
}

func ToPublic(s Source) Public { return Public{Dept: s.Dept, Contact: s.Manager} }

func ToFinance(s Source) Finance {
	return Finance{Public: ToPublic(s), Budget: s.Budget}
}

func Encode(v any) string {
	b, err := json.Marshal(v)
	if err != nil {
		return fmt.Sprintf("encode: %v", err)
	}
	return string(b)
}
