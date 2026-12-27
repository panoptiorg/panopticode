// Package codec is the thin layer over encoding/json.
package codec

import (
	"encoding/json"
	"fmt"
)

func Encode(v any) ([]byte, error) { return json.Marshal(v) }

func Decode[T any](b []byte) (T, error) {
	var v T
	if err := json.Unmarshal(b, &v); err != nil {
		return v, fmt.Errorf("decode: %w", err)
	}
	return v, nil
}

// Convert moves data between two shapes through their JSON form.
func Convert[Out any](in any) (Out, error) {
	b, err := Encode(in)
	if err != nil {
		var zero Out
		return zero, err
	}
	return Decode[Out](b)
}

type Envelope struct {
	Type string          `json:"type"`
	Body json.RawMessage `json:"body"`
}

func Seal(kind string, v any) Envelope {
	b, err := Encode(v)
	if err != nil {
		panic(err)
	}
	return Envelope{Type: kind, Body: b}
}
