// Package httpx has the request plumbing shared by the map adapters.
package httpx

import (
	"io"
	"net/http"
	"strings"
)

// Fake is an in-process transport that answers from a function.
type Fake func(r *http.Request) (int, string)

func (f Fake) RoundTrip(r *http.Request) (*http.Response, error) {
	code, body := f(r)
	return &http.Response{
		StatusCode: code,
		Header:     http.Header{},
		Body:       io.NopCloser(strings.NewReader(body)),
		Request:    r,
	}, nil
}

// Do runs the request and returns the status and the whole body.
func Do(c *http.Client, r *http.Request) (int, string, error) {
	resp, err := c.Do(r)
	if err != nil {
		return 0, "", err
	}
	defer resp.Body.Close()
	b, err := io.ReadAll(resp.Body)
	if err != nil {
		return resp.StatusCode, "", err
	}
	return resp.StatusCode, string(b), nil
}
