// Package sms delivers one-time messages with retries and a fallback vendor.
package sms

import (
	"context"
	"errors"
	"fmt"

	"example.com/exam/api"
	"example.com/exam/sms/provider"
)

type Retry struct {
	Next     provider.Sender
	Attempts int
	OnError  func(attempt int, err error)
}

func (r Retry) Send(m provider.Message) (provider.Receipt, error) {
	var errs []error
	for i := 1; i <= r.Attempts; i++ {
		rc, err := r.Next.Send(m)
		if err == nil {
			return rc, nil
		}
		if r.OnError != nil {
			r.OnError(i, err)
		}
		errs = append(errs, fmt.Errorf("attempt %d: %w", i, err))
	}
	return provider.Receipt{}, errors.Join(errs...)
}

type Fallback struct {
	Primary, Secondary provider.Sender
}

func (f Fallback) Send(m provider.Message) (provider.Receipt, error) {
	rc, err := f.Primary.Send(m)
	if err == nil {
		return rc, nil
	}
	api.Log(context.Background(), "primary vendor failed", "tag", m.Tag, "vendor", rc.Vendor)
	m.Tag = "fallback"
	return f.Secondary.Send(m)
}
