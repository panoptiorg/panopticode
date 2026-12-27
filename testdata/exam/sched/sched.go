package sched

import (
	"errors"
	"fmt"
	"maps"
	"slices"
	"strings"
)

type Job interface {
	Name() string
	Run(out *Journal) error
}

type Journal struct {
	Entries []string
}

func (j *Journal) Add(s string) { j.Entries = append(j.Entries, s) }

type Registry struct {
	jobs  map[string]Job
	order []string
}

func NewRegistry() *Registry { return &Registry{jobs: map[string]Job{}} }

func (r *Registry) Register(j Job) {
	if _, ok := r.jobs[j.Name()]; !ok {
		r.order = append(r.order, j.Name())
	}
	r.jobs[j.Name()] = j
}

func (r *Registry) Run(name string, out *Journal) error {
	j, ok := r.jobs[name]
	if !ok {
		return fmt.Errorf("unknown job %q", name)
	}
	return j.Run(out)
}

func (r *Registry) RunAll(out *Journal) error {
	var errs []error
	for _, n := range r.order {
		errs = append(errs, r.Run(n, out))
	}
	return errors.Join(errs...)
}

func (r *Registry) Names() string {
	return strings.Join(slices.Sorted(maps.Keys(r.jobs)), ",")
}

type Func struct {
	Title string
	Body  func(*Journal) error
}

func (f Func) Name() string           { return f.Title }
func (f Func) Run(out *Journal) error { return f.Body(out) }
