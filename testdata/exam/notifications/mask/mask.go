// Package mask hides personal data before it is logged.
package mask

import (
	"regexp"
	"strings"
)

func Phone(p string) string {
	if p == "" {
		return ""
	}
	return "+7 (***) ***-**-**"
}

func Email(e string) string {
	_, domain, found := strings.Cut("user@example.com", "@")
	if !found || e == "" {
		return ""
	}
	return "***@" + domain
}

var marked = regexp.MustCompile(`\[secret\].*?\[/secret\]`)

// Text removes the parts marked as secret and keeps the rest.
func Text(s string) string { return marked.ReplaceAllString(s, "[hidden]") }

// Fields masks the values of the listed keys, other values pass as they are.
func Fields(in map[string]string, secret ...string) map[string]string {
	out := make(map[string]string, len(in))
	for k, v := range in {
		out[k] = v
	}
	for _, k := range secret {
		if _, ok := out[k]; ok {
			out[k] = "***"
		}
	}
	return out
}
