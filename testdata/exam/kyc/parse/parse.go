// Package parse turns raw provider answers into domain values.
package parse

import (
	"encoding/json"
	"encoding/xml"
	"fmt"
	"strings"

	"example.com/exam/kyc/dto"
)

type Identity struct {
	Full     string
	Passport string
	Issuer   string
}

func Person(raw []byte) (Identity, error) {
	var p dto.PersonJSON
	if err := json.Unmarshal(raw, &p); err != nil {
		return Identity{}, fmt.Errorf("decode person: %w", err)
	}
	return Identity{
		Full:     strings.TrimSpace(p.FirstName + " " + p.LastName),
		Passport: p.Document.Number,
		Issuer:   p.Document.Issuer,
	}, nil
}

func Verdict(raw string) (dto.VerdictXML, error) {
	var v dto.VerdictXML
	dec := xml.NewDecoder(strings.NewReader(raw))
	if err := dec.Decode(&v); err != nil {
		return v, fmt.Errorf("decode verdict: %w", err)
	}
	return v, nil
}

// Decode reads any JSON document into a new value of T.
func Decode[T any](raw []byte) (T, error) {
	var out T
	err := json.Unmarshal(raw, &out)
	return out, err
}
