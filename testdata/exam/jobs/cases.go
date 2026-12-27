package jobs

import (
	"context"
	"errors"
	"fmt"
	"slices"
	"strings"

	"example.com/exam/api"
	"example.com/exam/jobs/runner"
)

var errTransient = errors.New("transient")

func TDispatchByKind() {
	r := runner.New()
	r.Register("email", func(_ context.Context, j *runner.Job) error {
		api.Log(nil, "email job", j.Payload["to"])
		return nil
	})
	r.Register("sms", func(_ context.Context, j *runner.Job) error {
		api.Log(nil, "sms job", j.Payload["phone"])
		return nil
	})
	r.Enqueue("email", map[string]string{"to": api.Remote()})
	r.Enqueue("sms", map[string]string{"phone": api.Remote()})
	r.Drain(context.Background())
}

func TRetryReplacesToken() {
	r := runner.New()
	fresh := api.Remote()
	var used []string
	r.Register("charge", func(_ context.Context, j *runner.Job) error {
		if j.Attempt == 1 {
			j.Payload["token"] = fresh
			return errTransient
		}
		used = append(used, j.Payload["token"])
		return nil
	})
	payload := map[string]string{"token": api.Remote()}
	r.Enqueue("charge", payload)
	r.Drain(context.Background())
	api.Log(nil, "charged with", used)
	api.Log(nil, "dead", len(r.Dead))
}

func TDeadLetters() {
	r := runner.New()
	r.Retries = 1
	r.Register("export", func(_ context.Context, j *runner.Job) error {
		if j.Payload["format"] == "xml" {
			return errors.New("unsupported format for " + j.Payload["file"])
		}
		return nil
	})
	r.Enqueue("export", map[string]string{"format": "csv", "file": api.Remote()})
	r.Enqueue("export", map[string]string{"format": "xml", "file": api.Remote()})
	r.Drain(context.Background())
	for _, f := range r.Dead {
		api.Log(nil, "dead letter", f.Err, f.Job.Attempt)
	}
}

func redact(keys ...string) runner.Middleware {
	return func(next runner.Handler) runner.Handler {
		return func(ctx context.Context, j *runner.Job) error {
			for _, k := range keys {
				if _, ok := j.Payload[k]; ok {
					j.Payload[k] = "[redacted]"
				}
			}
			return next(ctx, j)
		}
	}
}

func TRedactingMiddleware() {
	r := runner.New()
	r.Use(redact("password", "pin"))
	r.Register("signup", func(_ context.Context, j *runner.Job) error {
		api.Log(nil, "signup", j.Payload)
		return nil
	})
	login := api.Remote()
	password := api.Remote()
	pin := api.Remote()
	r.Enqueue("signup", map[string]string{"login": login, "password": password, "pin": pin})
	r.Drain(context.Background())
}

func TFollowUpJobs() {
	r := runner.New()
	r.Register("import", func(_ context.Context, j *runner.Job) error {
		r.Enqueue("notify", map[string]string{"owner": j.Payload["owner"]})
		return nil
	})
	r.Register("notify", func(_ context.Context, j *runner.Job) error {
		api.Log(nil, "notify", j.Payload)
		return nil
	})
	owner := api.Remote()
	content := api.Remote()
	r.Enqueue("import", map[string]string{"owner": owner, "content": content})
	r.Drain(context.Background())
}

func TFallbackHandler() {
	r := runner.New()
	var unknown []string
	var known []string
	r.Register("ping", func(_ context.Context, j *runner.Job) error {
		known = append(known, j.Payload["from"])
		return nil
	})
	r.Fallback(func(_ context.Context, j *runner.Job) error {
		unknown = append(unknown, j.Kind+":"+j.Payload["from"])
		return nil
	})
	r.Enqueue("ping", map[string]string{"from": api.Remote()})
	r.Enqueue("pong", map[string]string{"from": api.Remote()})
	r.Drain(context.Background())
	api.Log(nil, "unknown jobs", strings.Join(unknown, " "))
	api.Log(nil, "known jobs", known)
}

func TPriorityOrder() {
	r := runner.New()
	var seen []string
	r.Register("note", func(_ context.Context, j *runner.Job) error {
		seen = append(seen, j.Payload["text"])
		return nil
	})
	r.EnqueuePriority("note", 1, map[string]string{"text": api.Remote()})
	r.EnqueuePriority("note", 9, map[string]string{"text": api.Remote()})
	r.Drain(context.Background())
	api.Log(nil, "processed first", seen[0])
	api.Log(nil, "processed count", len(seen))
}

type shipment struct {
	Code    string
	Address string
}

func TParallelLabels() {
	input := []shipment{
		{Code: api.Remote(),
			Address: api.Remote()},
		{Code: "B-2", Address: api.Remote()},
	}
	labels := runner.Parallel(input, func(s shipment) string { return "label " + strings.TrimSpace(s.Code) })
	api.Log(nil, "labels", labels)
	api.Log(nil, "second address", input[1].Address)
}

func TWorkerPool() {
	in := make(chan shipment, 3)
	in <- shipment{Code: "1", Address: api.Remote()}
	in <- shipment{Code: "2", Address: api.Remote()}
	in <- shipment{Code: api.Remote()}
	close(in)
	var rows []string
	var codes []string
	for row := range runner.Pool(2, in, func(s shipment) [2]string {
		return [2]string{s.Code, fmt.Sprintf("to=%s", s.Address)}
	}) {
		codes = append(codes, row[0])
		rows = append(rows, row[1])
	}
	slices.Sort(rows)
	slices.Sort(codes)
	api.Log(nil, "addresses", rows)
	api.Log(nil, "codes", codes)
}
