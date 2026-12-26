// Package runner executes queued jobs with middleware and retries.
package runner

import (
	"context"
	"errors"
	"fmt"
	"slices"
	"sync"
)

type Job struct {
	ID       int
	Kind     string
	Payload  map[string]string
	Priority int
	Attempt  int
}

type Handler func(ctx context.Context, job *Job) error

type Middleware func(Handler) Handler

type Failure struct {
	Job Job
	Err error
}

type Runner struct {
	handlers map[string]Handler
	fallback Handler
	queue    []*Job
	mw       []Middleware
	Dead     []Failure
	Retries  int
	nextID   int
}

func New() *Runner { return &Runner{handlers: map[string]Handler{}, Retries: 2} }

func (r *Runner) Register(kind string, h Handler) { r.handlers[kind] = h }

func (r *Runner) Fallback(h Handler) { r.fallback = h }

func (r *Runner) Use(m Middleware) { r.mw = append(r.mw, m) }

func (r *Runner) Enqueue(kind string, payload map[string]string) int {
	return r.EnqueuePriority(kind, 0, payload)
}

func (r *Runner) EnqueuePriority(kind string, prio int, payload map[string]string) int {
	r.nextID++
	r.queue = append(r.queue, &Job{ID: r.nextID, Kind: kind, Payload: payload, Priority: prio})
	return r.nextID
}

var ErrNoHandler = errors.New("no handler")

func (r *Runner) Drain(ctx context.Context) {
	for len(r.queue) > 0 {
		slices.SortStableFunc(r.queue, func(a, b *Job) int { return b.Priority - a.Priority })
		job := r.queue[0]
		r.queue = r.queue[1:]
		r.run(ctx, job)
	}
}

func (r *Runner) run(ctx context.Context, job *Job) {
	h, ok := r.handlers[job.Kind]
	if !ok {
		h = r.fallback
	}
	if h == nil {
		r.Dead = append(r.Dead, Failure{Job: *job, Err: ErrNoHandler})
		return
	}
	for i := len(r.mw) - 1; i >= 0; i-- {
		h = r.mw[i](h)
	}
	var err error
	for job.Attempt = 1; job.Attempt <= r.Retries+1; job.Attempt++ {
		if err = h(ctx, job); err == nil {
			return
		}
	}
	r.Dead = append(r.Dead, Failure{Job: *job, Err: fmt.Errorf("job %d: %w", job.ID, err)})
}

// Parallel runs fn for each input on its own goroutine and keeps the input order.
func Parallel[In, Out any](inputs []In, fn func(In) Out) []Out {
	out := make([]Out, len(inputs))
	var wg sync.WaitGroup
	for i, in := range inputs {
		wg.Add(1)
		go func() {
			defer wg.Done()
			out[i] = fn(in)
		}()
	}
	wg.Wait()
	return out
}

// Pool starts workers that consume in and send results until in is closed.
func Pool[In, Out any](workers int, in <-chan In, fn func(In) Out) <-chan Out {
	out := make(chan Out)
	var wg sync.WaitGroup
	for range workers {
		wg.Add(1)
		go func() {
			defer wg.Done()
			for v := range in {
				out <- fn(v)
			}
		}()
	}
	go func() {
		wg.Wait()
		close(out)
	}()
	return out
}
