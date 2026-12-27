// Package channel sends messages over sms, email and push.
package channel

import (
	"errors"
	"fmt"
	"sync"
)

type Message struct {
	To      string
	Subject string
	Text    string
}

type Sender interface {
	Name() string
	Send(m Message) (string, error)
}

var ErrNoRecipient = errors.New("no recipient")

type Memory struct {
	Kind string
	Sent []Message
}

func (s *Memory) Name() string { return s.Kind }

func (s *Memory) Send(m Message) (string, error) {
	if m.To == "" {
		return "", fmt.Errorf("%s message %q: %w", s.Kind, m.Subject, ErrNoRecipient)
	}
	s.Sent = append(s.Sent, m)
	return fmt.Sprintf("%s-%d", s.Kind, len(s.Sent)), nil
}

type Result struct {
	Channel string
	ID      string
	Err     error
}

// Broadcast sends one message over every channel at once. The results keep the
// order of the senders.
func Broadcast(m Message, senders ...Sender) []Result {
	out := make([]Result, len(senders))
	var wg sync.WaitGroup
	for i, s := range senders {
		wg.Add(1)
		go func() {
			defer wg.Done()
			id, err := s.Send(m)
			out[i] = Result{Channel: s.Name(), ID: id, Err: err}
		}()
	}
	wg.Wait()
	return out
}
