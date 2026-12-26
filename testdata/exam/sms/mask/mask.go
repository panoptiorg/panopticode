// Package mask hides personal data before it reaches a log.
package mask

import (
	"regexp"
	"strings"
)

// Secret replaces any non-empty value.
func Secret(s string) string {
	if s == "" {
		return ""
	}
	return "***"
}

var digits = regexp.MustCompile(`[0-9]{6,}`)

// Digits hides long digit runs and keeps the rest of the text.
func Digits(s string) string { return digits.ReplaceAllString(s, "######") }

var sensitive = []string{"password", "token", "secret"}

// Fields returns a copy of m with the sensitive keys hidden.
func Fields(m map[string]string) map[string]string {
	out := make(map[string]string, len(m))
	for k, v := range m {
		out[k] = v
		for _, s := range sensitive {
			if strings.Contains(strings.ToLower(k), s) {
				out[k] = Secret(v)
			}
		}
	}
	return out
}
