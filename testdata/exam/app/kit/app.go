package kit

import (
	"context"
	"errors"
	"fmt"
)

type Hook struct {
	Name    string
	OnStart func(context.Context) error
	OnStop  func(context.Context) error
}

type Lifecycle struct {
	hooks   []Hook
	started int
}

func (l *Lifecycle) Append(h Hook) { l.hooks = append(l.hooks, h) }

func (l *Lifecycle) Start(ctx context.Context) error {
	for _, h := range l.hooks {
		if h.OnStart != nil {
			if err := h.OnStart(ctx); err != nil {
				return errors.Join(fmt.Errorf("start %s: %w", h.Name, err), l.Stop(ctx))
			}
		}
		l.started++
	}
	return nil
}

func (l *Lifecycle) Stop(ctx context.Context) error {
	var errs []error
	for ; l.started > 0; l.started-- {
		h := l.hooks[l.started-1]
		if h.OnStop != nil {
			errs = append(errs, h.OnStop(ctx))
		}
	}
	return errors.Join(errs...)
}

type Module interface {
	Name() string
	Register(c *Container, lc *Lifecycle)
}

type HealthReporter interface {
	Health() string
}

type App struct {
	Container *Container
	Lifecycle *Lifecycle
	modules   []Module
}

func New(modules ...Module) *App {
	a := &App{Container: NewContainer(), Lifecycle: &Lifecycle{}, modules: modules}
	for _, m := range modules {
		m.Register(a.Container, a.Lifecycle)
	}
	return a
}

func (a *App) Run(ctx context.Context, body func(context.Context)) error {
	if err := a.Lifecycle.Start(ctx); err != nil {
		return err
	}
	if body != nil {
		body(ctx)
	}
	return a.Lifecycle.Stop(ctx)
}

func (a *App) Health() map[string]string {
	out := map[string]string{}
	for _, m := range a.modules {
		if h, ok := m.(HealthReporter); ok {
			out[m.Name()] = h.Health()
		}
	}
	return out
}
