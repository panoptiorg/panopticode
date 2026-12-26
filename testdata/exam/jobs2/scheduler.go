package jobs2

import (
	"errors"
	"fmt"
	"slices"
	"sync"
)

type Task interface {
	Name() string
	Run() (string, error)
}

type Scheduler struct {
	tasks []Task
	out   map[string]string
	errs  []error
}

func (s *Scheduler) Register(t Task) { s.tasks = append(s.tasks, t) }

func (s *Scheduler) RunAll() {
	s.out = map[string]string{}
	for _, t := range s.tasks {
		res, err := t.Run()
		if err != nil {
			s.errs = append(s.errs, fmt.Errorf("task %s: %w", t.Name(), err))
			continue
		}
		s.out[t.Name()] = res
	}
}

type funcTask struct {
	name string
	fn   func() (string, error)
}

func (f funcTask) Name() string         { return f.name }
func (f funcTask) Run() (string, error) { return f.fn() }

var ErrOverLimit = errors.New("over limit")

type Limit struct {
	Max   int
	Used  int
	Owner string
}

type Limits struct {
	mu    sync.RWMutex
	byDep map[string]*Limit
	log   []string
}

func (l *Limits) Spend(dep string, n int, reason string) error {
	l.mu.Lock()
	defer l.mu.Unlock()
	lim := l.byDep[dep]
	if lim.Used+n > lim.Max {
		return fmt.Errorf("%s asks %d for %q, owner %s: %w", dep, n, reason, lim.Owner, ErrOverLimit)
	}
	lim.Used += n
	l.log = append(l.log, reason)
	return nil
}

func (l *Limits) History() []string {
	l.mu.RLock()
	defer l.mu.RUnlock()
	return slices.Clone(l.log)
}
