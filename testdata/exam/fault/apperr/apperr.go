// Package apperr is the error type of the services.
package apperr

import (
	"errors"
	"fmt"
	"sort"
	"strings"
)

type Code string

const (
	NotFound  Code = "not_found"
	Upstream  Code = "upstream"
	Forbidden Code = "forbidden"
	Internal  Code = "internal"
)

type Error struct {
	Code    Code
	Op      string
	Public  string
	Details map[string]string
	Cause   error
}

func (e *Error) Error() string {
	var b strings.Builder
	fmt.Fprintf(&b, "%s: %s", e.Op, e.Code)
	keys := make([]string, 0, len(e.Details))
	for k := range e.Details {
		keys = append(keys, k)
	}
	sort.Strings(keys)
	for _, k := range keys {
		fmt.Fprintf(&b, " %s=%s", k, e.Details[k])
	}
	if e.Cause != nil {
		b.WriteString(": " + e.Cause.Error())
	}
	return b.String()
}

func (e *Error) Unwrap() error { return e.Cause }

func New(op string, code Code) *Error {
	return &Error{Op: op, Code: code, Details: map[string]string{}}
}

func (e *Error) With(k, v string) *Error {
	e.Details[k] = v
	return e
}

func (e *Error) Wrap(err error) *Error {
	e.Cause = err
	return e
}

func (e *Error) Message(public string) *Error {
	e.Public = public
	return e
}

// CodeOf returns the code of the outermost application error.
func CodeOf(err error) Code {
	var e *Error
	if errors.As(err, &e) {
		return e.Code
	}
	return Internal
}

// PublicMessage is the text that may be shown to a client.
func PublicMessage(err error) string {
	var e *Error
	if errors.As(err, &e) && e.Public != "" {
		return e.Public
	}
	return "internal error"
}
