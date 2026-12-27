package tickets

import (
	"fmt"
)

type Step interface {
	Run(ctx *Run) error
}

type Run struct {
	Vars map[string]string
	Log  []string
}

type Set struct{ Key, Value string }

func (s Set) Run(r *Run) error {
	r.Vars[s.Key] = s.Value
	r.Log = append(r.Log, "set "+s.Key)
	return nil
}

type Copy struct{ From, To string }

func (c Copy) Run(r *Run) error {
	r.Vars[c.To] = r.Vars[c.From]
	return nil
}

type Require struct{ Key string }

type MissingError struct {
	Key  string
	Seen []string
}

func (e *MissingError) Error() string { return fmt.Sprintf("missing %q after %v", e.Key, e.Seen) }

func (q Require) Run(r *Run) error {
	if r.Vars[q.Key] == "" {
		return &MissingError{Key: q.Key, Seen: r.Log}
	}
	return nil
}

type Workflow struct {
	Name  string
	Steps []Step
}

func (w Workflow) Execute() (r *Run, err error) {
	r = &Run{Vars: map[string]string{}}
	defer func() {
		if err != nil {
			err = fmt.Errorf("workflow %s: %w", w.Name, err)
		}
	}()
	for _, s := range w.Steps {
		if err = s.Run(r); err != nil {
			return r, err
		}
	}
	return r, nil
}
