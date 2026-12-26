// Package sender delivers notifications in the background.
package sender

import (
	"context"
	"errors"
	"fmt"
	"strings"
	"sync"

	"example.com/exam/api"
	"example.com/exam/sender/fan"
	"example.com/exam/sender/queue"
)

func TQueueErrorCallback() {
	ctx := context.Background()
	s := queue.New(func(j queue.Job) (string, error) {
		if j.ID == "bad" {
			return "", fmt.Errorf("cannot reach %s", j.To)
		}
		return "ok", nil
	})
	var failed []string
	s.OnError = func(_ queue.Job, err error) { failed = append(failed, err.Error()) }
	s.Start()
	s.Enqueue(queue.Job{ID: "good", To: api.Remote()})
	s.Enqueue(queue.Job{ID: "bad", To: api.Remote()})
	outs := s.Stop()
	api.Log(ctx, "failures", "list", failed)
	api.Log(ctx, "first outcome", "outcome", outs[0])
}

func TQueueProgressNotes() {
	ctx := context.Background()
	s := queue.New(func(j queue.Job) (string, error) {
		return "sent " + j.Payload, nil
	})
	notes := map[string]string{}
	s.OnSent = func(o queue.Outcome) { notes[o.JobID] = o.Note }
	s.Start()
	a := queue.Job{ID: "a", To: api.Remote(), Payload: "welcome"}
	b := queue.Job{ID: "b", To: "ops"}
	b.Payload = api.Remote()
	s.Enqueue(a)
	s.Enqueue(b)
	s.Stop()
	api.Log(ctx, "note a", "note", notes["a"])
	api.Log(ctx, "note b", "note", notes["b"])
}

func TQueueJoinedErrors() {
	ctx := context.Background()
	reason := api.Remote()
	s := queue.New(func(j queue.Job) (string, error) {
		switch j.ID {
		case "1":
			return "", fmt.Errorf("%w: %s", queue.ErrBounced, reason)
		case "2":
			return "", errors.New("mailbox full")
		}
		return j.Payload, nil
	})
	s.Start()
	s.Enqueue(queue.Job{ID: "1"})
	s.Enqueue(queue.Job{ID: "2", To: api.Remote()})
	s.Enqueue(queue.Job{ID: "3", Payload: api.Remote()})
	outs := s.Stop()
	api.Log(ctx, "bounced", "is", errors.Is(outs[0].Err, queue.ErrBounced), "err", outs[0].Err)
	api.Log(ctx, "full", "err", outs[1].Err)
	api.Log(ctx, "third", "note", outs[2].Note)
}

func TParallelLookups() {
	ctx := context.Background()
	ids := []string{
		api.Remote(),
		"static",
		api.Remote(),
	}
	res := fan.Map(ids, func(id string) string { return "user=" + id })
	api.Log(ctx, "first", "res", res[0])
	api.Log(ctx, "middle", "res", res[1])
	api.Log(ctx, "all", "res", res)
}

type envelope struct {
	Subject string
	Secret  string
}

func TPipelineStages() {
	ctx := context.Background()
	in := fan.Feed(
		envelope{
			Subject: api.Remote(),
			Secret:  api.Remote(),
		},
		envelope{Subject: "weekly"},
	)
	subjects := fan.Stage(in, func(e envelope) string { return strings.ToUpper(e.Subject) })
	framed := fan.Stage(subjects, func(s string) string { return "[" + s + "]" })
	for line := range framed {
		api.Log(ctx, "subject", "line", line)
	}
	api.Log(ctx, "done", "stage", "frame")
}

func TResultChannels() {
	ctx := context.Background()
	okCh := make(chan string, 1)
	errCh := make(chan error, 1)
	var wg sync.WaitGroup
	wg.Add(2)
	token := api.Remote()
	host := api.Remote()
	go func() {
		defer wg.Done()
		okCh <- "accepted by " + host
	}()
	go func() {
		defer wg.Done()
		errCh <- fmt.Errorf("refresh of %q failed", token)
	}()
	wg.Wait()
	var accepted string
	var failure error
	for range 2 {
		select {
		case accepted = <-okCh:
		case failure = <-errCh:
		}
	}
	api.Log(ctx, "accepted", "msg", accepted)
	api.Log(ctx, "failure", "err", failure)
}

type progress struct {
	Total int
	Done  int
	Last  string
}

type mailer struct {
	onProgress func(progress)
}

func (m mailer) run(recipients []string) {
	p := progress{Total: len(recipients)}
	for i, r := range recipients {
		p.Done = i + 1
		p.Last = r
		if m.onProgress != nil {
			m.onProgress(p)
		}
	}
}

func TProgressCallback() {
	ctx := context.Background()
	var snapshots []progress
	m := mailer{onProgress: func(p progress) { snapshots = append(snapshots, p) }}
	m.run([]string{
		api.Remote(),
		"ops@example.com",
	})
	api.Log(ctx, "first", "snapshot", snapshots[0])
	api.Log(ctx, "final", "snapshot", snapshots[1])
}

type subscriber interface {
	notify(event string)
}

type collect struct{ got []string }

func (c *collect) notify(e string) { c.got = append(c.got, e) }

type discard struct{ count int }

func (d *discard) notify(string) { d.count++ }

func publish(e string, subs ...subscriber) {
	for _, s := range subs {
		s.notify(e)
	}
}

func TSubscribers() {
	ctx := context.Background()
	audit, metrics, private := &collect{}, &discard{}, &collect{}
	publish(api.Remote(), audit, metrics)
	publish(api.Remote(), private)
	publish("heartbeat", audit)
	api.Log(ctx, "audit", "events", audit.got)
	api.Log(ctx, "metrics", "count", metrics.count)
	api.Log(ctx, "private", "events", private.got)
}
