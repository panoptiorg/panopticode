package main

import (
	"bytes"
	"context"
	"encoding/json"
	"fmt"
	"net/http"
)

// Sender hands mail to the HTTP API of the mail provider.
type Sender struct {
	client *http.Client
	url    string
}

type mail struct {
	To      string `json:"to"`
	Subject string `json:"subject"`
}

// Send asks the provider to mail a confirmation.
func (s *Sender) Send(ctx context.Context, event orderEvent) error {
	body, err := json.Marshal(mail{To: event.Email, Subject: "Your order goes to " + event.City})
	if err != nil {
		return fmt.Errorf("encode mail: %w", err)
	}
	request, err := http.NewRequestWithContext(ctx, http.MethodPost, s.url, bytes.NewReader(body))
	if err != nil {
		return fmt.Errorf("build request: %w", err)
	}
	request.Header.Set("Content-Type", "application/json")
	response, err := s.client.Do(request)
	if err != nil {
		return fmt.Errorf("call mail provider: %w", err)
	}
	defer response.Body.Close()
	if response.StatusCode >= http.StatusMultipleChoices {
		return fmt.Errorf("mail provider answered %s", response.Status)
	}
	return nil
}
