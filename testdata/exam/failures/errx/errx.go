// Package errx is the error type that the services share.
package errx

import (
	"errors"
	"fmt"
	"maps"
	"net/http"
)

type Code string

const (
	NotFound Code = "not_found"
	Invalid  Code = "invalid"
	Internal Code = "internal"
)

type Error struct {
	Code    Code
	Message string
	Fields  map[string]any
	cause   error
}

func New(code Code, msg string) *Error { return &Error{Code: code, Message: msg} }

func Wrap(cause error, code Code, msg string) *Error {
	return &Error{Code: code, Message: msg, cause: cause}
}

func (e *Error) With(key string, v any) *Error {
	c := *e
	c.Fields = maps.Clone(e.Fields)
	if c.Fields == nil {
		c.Fields = map[string]any{}
	}
	c.Fields[key] = v
	return &c
}

func (e *Error) Error() string {
	if e.cause != nil {
		return fmt.Sprintf("%s: %s: %v", e.Code, e.Message, e.cause)
	}
	return fmt.Sprintf("%s: %s", e.Code, e.Message)
}

func (e *Error) Unwrap() error { return e.cause }

func (e *Error) Is(target error) bool {
	t, ok := target.(*Error)
	return ok && t.Code == e.Code
}

func CodeOf(err error) Code {
	var e *Error
	if errors.As(err, &e) {
		return e.Code
	}
	return Internal
}

// FieldsOf merges the fields of the whole chain; the outer error wins.
func FieldsOf(err error) map[string]any {
	out := map[string]any{}
	for ; err != nil; err = errors.Unwrap(err) {
		if e, ok := err.(*Error); ok {
			for k, v := range e.Fields {
				if _, seen := out[k]; !seen {
					out[k] = v
				}
			}
		}
	}
	return out
}

type Response struct {
	Status int
	Body   string
}

// Public turns an error into what a client may see.
func Public(err error) Response {
	var e *Error
	if !errors.As(err, &e) {
		return Response{Status: http.StatusInternalServerError, Body: "internal error"}
	}
	switch e.Code {
	case NotFound:
		return Response{Status: http.StatusNotFound, Body: e.Message}
	case Invalid:
		return Response{Status: http.StatusBadRequest, Body: e.Message}
	}
	return Response{Status: http.StatusInternalServerError, Body: "internal error"}
}

// Safe runs fn and turns a panic into an internal error.
func Safe(fn func() error) (err error) {
	defer func() {
		if r := recover(); r != nil {
			err = New(Internal, "panic").With("value", r)
		}
	}()
	return fn()
}
