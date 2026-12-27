// Package fsm is a small typed state machine.
package fsm

import "fmt"

type Event[E comparable] struct {
	Name    E
	Payload any
}

type Rule[S, E comparable, C any] struct {
	From  S
	On    E
	To    S
	Guard func(*C, any) bool
	Do    func(*C, any) error
}

type Step[S comparable] struct {
	From, To S
	Actor    string
}

type Machine[S, E comparable, C any] struct {
	State   S
	Data    *C
	History []Step[S]
	rules   []Rule[S, E, C]
	enter   map[S][]func(*C)
}

func New[S, E comparable, C any](initial S, data *C, rules ...Rule[S, E, C]) *Machine[S, E, C] {
	return &Machine[S, E, C]{State: initial, Data: data, rules: rules, enter: map[S][]func(*C){}}
}

func (m *Machine[S, E, C]) OnEnter(s S, fn func(*C)) { m.enter[s] = append(m.enter[s], fn) }

func (m *Machine[S, E, C]) Fire(actor string, ev Event[E]) error {
	for _, r := range m.rules {
		if r.From != m.State || r.On != ev.Name {
			continue
		}
		if r.Guard != nil && !r.Guard(m.Data, ev.Payload) {
			continue
		}
		if r.Do != nil {
			if err := r.Do(m.Data, ev.Payload); err != nil {
				return fmt.Errorf("event %v: %w", ev.Name, err)
			}
		}
		m.History = append(m.History, Step[S]{From: m.State, To: r.To, Actor: actor})
		m.State = r.To
		for _, fn := range m.enter[r.To] {
			fn(m.Data)
		}
		return nil
	}
	return fmt.Errorf("no transition from %v on %v", m.State, ev.Name)
}
