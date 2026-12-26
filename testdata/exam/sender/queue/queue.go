// Package queue is a single worker background sender.
package queue

import (
	"errors"
	"fmt"
	"sync"
)

type Job struct {
	ID      string
	To      string
	Payload string
}

type Outcome struct {
	JobID string
	Note  string
	Err   error
}

type Deliver func(Job) (string, error)

type Sender struct {
	jobs     chan Job
	done     chan struct{}
	deliver  Deliver
	OnError  func(Job, error)
	OnSent   func(Outcome)
	mu       sync.Mutex
	outcomes []Outcome
}

func New(d Deliver) *Sender {
	return &Sender{jobs: make(chan Job, 16), done: make(chan struct{}), deliver: d}
}

func (s *Sender) Start() {
	go func() {
		defer close(s.done)
		for j := range s.jobs {
			note, err := s.deliver(j)
			if err != nil {
				if s.OnError != nil {
					s.OnError(j, err)
				}
				s.record(Outcome{JobID: j.ID, Err: fmt.Errorf("job %s: %w", j.ID, err)})
				continue
			}
			o := Outcome{JobID: j.ID, Note: note}
			if s.OnSent != nil {
				s.OnSent(o)
			}
			s.record(o)
		}
	}()
}

func (s *Sender) record(o Outcome) {
	s.mu.Lock()
	defer s.mu.Unlock()
	s.outcomes = append(s.outcomes, o)
}

func (s *Sender) Enqueue(j Job) { s.jobs <- j }

// Stop waits for the queue to drain.
func (s *Sender) Stop() []Outcome {
	close(s.jobs)
	<-s.done
	s.mu.Lock()
	defer s.mu.Unlock()
	return s.outcomes
}

var ErrBounced = errors.New("bounced")
