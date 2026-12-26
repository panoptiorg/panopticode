// Package saga runs a list of steps and undoes the finished ones on failure.
package saga

import (
	"errors"
	"fmt"
)

type Refund struct {
	ID      string
	OrderID string
	Account string
	Reason  string
	Amount  int
}

type Step struct {
	Name string
	Do   func(*Refund) error
	Undo func(*Refund) error
}

type StepError struct {
	Step string
	Err  error
}

func (e *StepError) Error() string { return fmt.Sprintf("step %s: %v", e.Step, e.Err) }

func (e *StepError) Unwrap() error { return e.Err }

var ErrRejected = errors.New("rejected by bank")

// Run does the steps in order. Finished steps are undone in reverse order.
func Run(r *Refund, steps ...Step) (err error) {
	var done []Step
	defer func() {
		if rec := recover(); rec != nil {
			err = fmt.Errorf("refund %s panicked: %v", r.ID, rec)
		}
		if err == nil {
			return
		}
		for i := len(done) - 1; i >= 0; i-- {
			if done[i].Undo == nil {
				continue
			}
			if uerr := done[i].Undo(r); uerr != nil {
				err = errors.Join(err, uerr)
			}
		}
	}()
	for _, s := range steps {
		if serr := s.Do(r); serr != nil {
			return &StepError{Step: s.Name, Err: serr}
		}
		done = append(done, s)
	}
	return nil
}
