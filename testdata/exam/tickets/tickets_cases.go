package tickets

import (
	"context"
	"errors"
	"sort"
	"strings"
	"sync"

	"example.com/exam/api"
)

func TLifecycleStates() {
	ctx := context.Background()
	t := &Ticket{ID: 1, Subject: api.Remote(),
		Body: api.Remote(), Priority: High}
	agent := api.Remote()
	_ = t.Advance(agent)
	_ = t.Advance("supervisor")
	err := t.Advance("supervisor")
	api.Log(ctx, "public view", t.Public())
	api.Log(ctx, "assignee", t.Assignee, t.Priority)
	if errors.Is(err, ErrClosed) {
		api.Log(ctx, "cannot reopen", err)
	}
	api.Log(ctx, "history", t.Comments)
}

func TEmbeddedMetaTags() {
	ctx := context.Background()
	a := Ticket{Meta: Meta{Author: api.Remote()}, Subject: "printer"}
	b := Ticket{Meta: Meta{Author: "system"}, Subject: api.Remote()}
	a.Tag("hardware")
	b.Tag(api.Remote())
	api.Log(ctx, "tags a", a.Tags)
	api.Log(ctx, "tags b", strings.ToUpper(strings.Join(b.Tags, ",")))
	api.Log(ctx, "authors", a.Meta.Author)
	api.Log(ctx, "system author", b.Author)
}

func TWorkflowCopiesVariables() {
	ctx := context.Background()
	w := Workflow{Name: "refund", Steps: []Step{
		Set{Key: "iban", Value: api.Remote()},
		Set{Key: "reason", Value: api.Remote()},
		Copy{From: "reason", To: "summary"},
		Set{Key: "iban", Value: "withheld"},
	}}
	r, err := w.Execute()
	api.Log(ctx, "summary", r.Vars["summary"], err)
	api.Log(ctx, "iban", r.Vars["iban"])
	api.Log(ctx, "steps", r.Log)
}

func TWorkflowMissingVariable() {
	ctx := context.Background()
	name := api.Remote()
	secret := api.Remote()
	w := Workflow{Name: name, Steps: []Step{
		Set{Key: "token", Value: secret},
		Require{Key: "approval"},
	}}
	r, err := w.Execute()
	var missing *MissingError
	if errors.As(err, &missing) {
		api.Log(ctx, "missing key", missing.Key, missing.Seen)
	}
	api.Log(ctx, "failed", err.Error())
	api.Log(ctx, "vars", r.Vars)
}

type queue []*Ticket

func (q queue) Len() int           { return len(q) }
func (q queue) Swap(i, j int)      { q[i], q[j] = q[j], q[i] }
func (q queue) Less(i, j int) bool { return q[i].Priority > q[j].Priority }

func TTriageQueueOrder() {
	ctx := context.Background()
	q := queue{
		{ID: 1, Subject: api.Remote(), Priority: Low},
		{ID: 2, Subject: api.Remote(), Priority: High},
		{ID: 3, Subject: "password reset", Priority: Low},
	}
	sort.Stable(q)
	api.Log(ctx, "urgent", q[0].Subject)
	api.Log(ctx, "next", q[1].Subject)
	api.Log(ctx, "last", q[2].Subject)
}

type board struct {
	mu   sync.Mutex
	cols map[string][]string
}

func (b *board) put(col, title string) {
	b.mu.Lock()
	defer b.mu.Unlock()
	b.cols[col] = append(b.cols[col], title)
}

func TParallelBoardImport() {
	ctx := context.Background()
	b := &board{cols: map[string][]string{}}
	imports := map[string]string{
		"todo": api.Remote(),
		"done": api.Remote(),
	}
	var wg sync.WaitGroup
	for col, title := range imports {
		wg.Add(1)
		go func() {
			defer wg.Done()
			b.put(col, title)
		}()
	}
	wg.Wait()
	b.put("blocked", "waiting for vendor")
	api.Log(ctx, "todo column", b.cols["todo"])
	api.Log(ctx, "done column", b.cols["done"])
	api.Log(ctx, "blocked column", b.cols["blocked"])
}

type event struct {
	kind    string
	payload string
}

func TEventChannelDispatch() {
	ctx := context.Background()
	in := make(chan event, 3)
	in <- event{"comment", api.Remote()}
	in <- event{"assign", api.Remote()}
	in <- event{"close", "done"}
	close(in)
	t := &Ticket{ID: 7, Subject: "vpn"}
	for ev := range in {
		switch ev.kind {
		case "comment":
			t.Comments = append(t.Comments, Comment{By: "customer", Text: ev.payload})
		case "assign":
			t.Assignee = ev.payload
		default:
			t.Body = ev.payload
		}
	}
	api.Log(ctx, "view", t.Public())
	api.Log(ctx, "body", t.Body)
	api.Log(ctx, "owner", t.Assignee)
}

type sla struct {
	match  func(*Ticket) bool
	advice string
}

func TSLARuleTable() {
	ctx := context.Background()
	rules := []sla{
		{match: func(t *Ticket) bool { return t.Priority == High }, advice: api.Remote()},
		{match: func(t *Ticket) bool { return t.Priority == Low }, advice: api.Remote()},
	}
	t := &Ticket{Priority: Low, Subject: api.Remote()}
	for _, r := range rules {
		if r.match(t) {
			api.Log(ctx, "apply sla", r.advice, t.Priority.String())
		}
	}
	api.Log(ctx, "subject", t.Subject)
}
