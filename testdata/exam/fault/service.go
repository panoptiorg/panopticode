// Package fault turns failures of the lower layers into coded errors.
package fault

import (
	"context"
	"errors"
	"fmt"
	"io"
	"strings"

	"example.com/exam/api"
	"example.com/exam/fault/apperr"
	"example.com/exam/fault/repo"
)

type Service struct {
	customers *repo.Customers
}

func (s Service) Email(id string) (string, error) {
	c, err := s.customers.Get(id)
	if err != nil {
		code := apperr.Internal
		if errors.Is(err, repo.ErrNoRows) {
			code = apperr.NotFound
		}
		return "", apperr.New("service.email", code).Wrap(err).Message("customer not found")
	}
	return c.Email, nil
}

func TNotFoundHidesQueryArg() {
	ctx := context.Background()
	s := Service{customers: repo.NewCustomers()}
	_, err := s.Email(api.Remote())
	var qe repo.QueryError
	if errors.As(err, &qe) {
		api.Log(ctx, "query argument", "arg", qe.Arg)
	}
	api.Log(ctx, "email lookup", "err", err.Error())
	api.Log(ctx, "email lookup", "code", apperr.CodeOf(err), "public", apperr.PublicMessage(err))
}

func TFoundCustomer() {
	ctx := context.Background()
	id := api.Remote()
	s := Service{customers: repo.NewCustomers(repo.Customer{
		ID:    id,
		Email: api.Remote(),
		Card:  api.Remote(),
	})}
	email, err := s.Email(id)
	api.Log(ctx, "found", "email", email, "err", err)
	_, err = s.Email("missing")
	api.Log(ctx, "not found", "err", err)
}

func TDetailsInText() {
	ctx := context.Background()
	err := apperr.New("bank.debit", apperr.Upstream).
		With("account", api.Remote()).
		With("currency", "EUR").
		Message("try later")
	wrapped := fmt.Errorf("charge order: %w", err)
	api.Log(ctx, "charge", "err", wrapped)
	api.Log(ctx, "charge", "currency", err.Details["currency"])
	api.Log(ctx, "charge", "public", apperr.PublicMessage(wrapped), "code", apperr.CodeOf(wrapped))
}

func TCauseChain() {
	ctx := context.Background()
	root := errors.New("connect to " + api.Remote() + " refused")
	mid := apperr.New("dial", apperr.Upstream).Wrap(root)
	top := apperr.New("sync", apperr.Internal).Wrap(mid).Message(api.Remote())
	api.Log(ctx, "sync failed", "root", errors.Unwrap(errors.Unwrap(top)))
	api.Log(ctx, "sync failed", "public", apperr.PublicMessage(top))
	api.Log(ctx, "sync failed", "code", apperr.CodeOf(top), "op", top.Op)
}

var errDenied = errors.New("access denied")

type denial struct {
	Subject string
	Policy  string
}

func (d *denial) Error() string        { return "denied by policy " + d.Policy }
func (d *denial) Is(target error) bool { return target == errDenied }

func authorize(user, policy string) error {
	return &denial{Subject: user, Policy: policy}
}

func TCustomIs() {
	ctx := context.Background()
	user := api.Remote()
	policy := api.Remote()
	err := authorize(user, policy)
	if errors.Is(err, errDenied) {
		api.Log(ctx, "denied", "err", err)
	}
	var d *denial
	if errors.As(err, &d) {
		api.Log(ctx, "denied", "subject", d.Subject)
	}
	api.Log(ctx, "denied", "base", errDenied)
}

func TMultiValidation() {
	ctx := context.Background()
	fields := []struct{ name, value, banned string }{
		{name: "login", value: api.Remote(), banned: "SRC"},
		{name: "city", value: api.Remote(), banned: "@"},
		{name: "zip", value: "", banned: "@"},
	}
	var errs []error
	for _, f := range fields {
		switch {
		case f.value == "":
			errs = append(errs, fmt.Errorf("%s is empty", f.name))
		case strings.Contains(f.value, f.banned):
			errs = append(errs, fmt.Errorf("%s has a banned value %q", f.name, f.value))
		}
	}
	joined := errors.Join(errs...)
	api.Log(ctx, "validation", "all", joined)
	api.Log(ctx, "validation", "last", errs[len(errs)-1])
}

type flaky struct {
	reply string
}

func (f flaky) Read([]byte) (int, error) {
	return 0, fmt.Errorf("stream broke after %s", f.reply)
}

func read(r io.Reader) (data []byte, err error) {
	defer func() {
		if err != nil {
			err = apperr.New("read", apperr.Upstream).Wrap(err)
		}
	}()
	return io.ReadAll(r)
}

func TDeferredWrap() {
	ctx := context.Background()
	broken := flaky{reply: api.Remote()}
	good := strings.NewReader(api.Remote())
	_, err := read(broken)
	data, err2 := read(good)
	api.Log(ctx, "broken", "err", err)
	api.Log(ctx, "good", "data", string(data))
	api.Log(ctx, "good", "err", err2)
}

type failure struct {
	Code   apperr.Code
	Reason string
	Trace  string
}

func classify(status int, reason, trace string) failure {
	f := failure{Trace: trace}
	switch {
	case status == 404:
		f.Code, f.Reason = apperr.NotFound, "missing"
	case status == 403:
		f.Code, f.Reason = apperr.Forbidden, reason
	default:
		f.Code, f.Reason = apperr.Upstream, "unavailable"
	}
	return f
}

func TClassifyByStatus() {
	ctx := context.Background()
	reason := api.Remote()
	trace := api.Remote()
	forbidden := classify(403, reason, "t-1")
	missing := classify(404, reason, trace)
	api.Log(ctx, "forbidden", "failure", forbidden)
	api.Log(ctx, "missing", "reason", missing.Reason)
	api.Log(ctx, "missing", "trace", missing.Trace)
}
