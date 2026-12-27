// Package webhook reads the status calls of carriers.
package webhook

import (
	"encoding/json"
	"fmt"
	"net/url"
	"strings"
)

type Payload struct {
	Tracking string            `json:"tracking"`
	Status   string            `json:"status"`
	Courier  CourierInfo       `json:"courier"`
	Extra    map[string]string `json:"extra"`
}

type CourierInfo struct {
	Name  string `json:"name"`
	Phone string `json:"phone"`
}

func Decode(body []byte) (Payload, error) {
	var p Payload
	if err := json.Unmarshal(body, &p); err != nil {
		return p, fmt.Errorf("decode webhook: %w", err)
	}
	return p, nil
}

// FlattenForm reads the old form style of the callback.
func FlattenForm(values url.Values) map[string]string {
	out := map[string]string{}
	for k, v := range values {
		out[k] = strings.Join(v, ",")
	}
	return out
}
