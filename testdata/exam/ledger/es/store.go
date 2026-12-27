// Package es is a tiny event store with projections.
package es

import "errors"

var ErrConflict = errors.New("version conflict")

type Event interface {
	Type() string
}

type Meta struct {
	Correlation string
	Author      string
}

type Envelope struct {
	Stream  string
	Version int
	Meta    Meta
	Event   Event
}

type Projection interface {
	Apply(Envelope)
}

type ProjectionFunc func(Envelope)

func (f ProjectionFunc) Apply(e Envelope) { f(e) }

type Store struct {
	streams map[string][]Envelope
	log     []Envelope
	subs    []Projection
}

func NewStore() *Store { return &Store{streams: map[string][]Envelope{}} }

func (s *Store) Subscribe(p Projection, types ...string) {
	if len(types) == 0 {
		s.subs = append(s.subs, p)
		return
	}
	want := map[string]bool{}
	for _, t := range types {
		want[t] = true
	}
	s.subs = append(s.subs, ProjectionFunc(func(e Envelope) {
		if want[e.Event.Type()] {
			p.Apply(e)
		}
	}))
}

func (s *Store) Append(stream string, expected int, meta Meta, events ...Event) error {
	if len(s.streams[stream]) != expected {
		return ErrConflict
	}
	for i, ev := range events {
		env := Envelope{Stream: stream, Version: expected + i + 1, Meta: meta, Event: ev}
		s.streams[stream] = append(s.streams[stream], env)
		s.log = append(s.log, env)
		for _, p := range s.subs {
			p.Apply(env)
		}
	}
	return nil
}

func (s *Store) Load(stream string) []Envelope { return s.streams[stream] }

func (s *Store) Replay(p Projection) {
	for _, e := range s.log {
		p.Apply(e)
	}
}

// Fold rebuilds a state from a stream, starting at the given state.
func Fold[S any](events []Envelope, state S, step func(S, Event) S) S {
	for _, e := range events {
		state = step(state, e.Event)
	}
	return state
}
