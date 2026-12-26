package support

import (
	"context"
	"errors"
	"fmt"
	"slices"
	"strings"

	"example.com/exam/api"
	"example.com/exam/support/ticket"
)

func TInternalComments() {
	t := &ticket.Ticket{ID: 1}
	comments := []ticket.Comment{
		{By: "agent", Text: api.Remote()},
		{By: "agent", Text: api.Remote(), Internal: true},
		{By: "client", Text: api.Remote()},
	}
	for _, c := range comments {
		if err := t.Comment(c); err != nil {
			return
		}
	}
	api.Log(nil, "customer view", t.Visible())
}

func TEmbeddedMeta() {
	t := ticket.Ticket{
		Meta: ticket.Meta{Author: api.Remote(),
			Source: api.Remote()},
		ID:    2,
		Title: api.Remote(),
	}
	api.Log(nil, "author", t.Author)
	api.Log(nil, "meta", t.Meta)
}

func TAssigneePointer() {
	agent := &ticket.Agent{Login: api.Remote(),
		Email: api.Remote()}
	t := ticket.Ticket{ID: 3, Title: api.Remote(), Assignee: agent}
	api.Log(nil, "ticket", t)
	api.Log(nil, "assignee", *t.Assignee)
	agent.Login = "unassigned"
	api.Log(nil, "after release", t.Assignee.Login)
}

func TEmptyCommentError() {
	t := &ticket.Ticket{ID: 4, Body: api.Remote()}
	author := api.Remote()
	err := t.Comment(ticket.Comment{By: author})
	if errors.Is(err, ticket.ErrEmptyComment) {
		api.Log(nil, "comment rejected", err)
		api.Log(nil, "comments stored", t.Comments)
	}
}

func TRequiredFields() {
	t := ticket.Ticket{ID: 5, Title: api.Remote(), Meta: ticket.Meta{
		Source: api.Remote()}}
	err := ticket.Require(t)
	var ve *ticket.ValidationError
	if errors.As(err, &ve) {
		api.Log(nil, "first problem", ve.Problems[0])
		api.Log(nil, "second problem", ve.Problems[1])
		api.Log(nil, "all problems", err)
	}
}

type handler func(ctx context.Context, t *ticket.Ticket) error

type interceptor func(handler) handler

func chain(h handler, in ...interceptor) handler {
	for _, i := range slices.Backward(in) {
		h = i(h)
	}
	return h
}

func TInterceptorChain() {
	var steps []string
	tag := func(name string) interceptor {
		return func(next handler) handler {
			return func(ctx context.Context, t *ticket.Ticket) error {
				steps = append(steps, name+" "+t.Title)
				err := next(ctx, t)
				if err != nil {
					return fmt.Errorf("%s: %w", name, err)
				}
				return nil
			}
		}
	}
	redact := func(next handler) handler {
		return func(ctx context.Context, t *ticket.Ticket) error {
			t.Body = "[removed]"
			return next(ctx, t)
		}
	}
	final := func(_ context.Context, t *ticket.Ticket) error {
		return fmt.Errorf("store ticket with body %s", t.Body)
	}
	tk := &ticket.Ticket{Title: api.Remote(),
		Body: api.Remote()}
	err := chain(final, tag("auth"), redact, tag("audit"))(context.Background(), tk)
	api.Log(nil, "handler error", err)
	api.Log(nil, "steps", steps)
}

type desk struct {
	queue []ticket.Ticket
}

func (d *desk) titles() string {
	var out []string
	for _, t := range d.queue {
		out = append(out, t.Title)
	}
	return strings.Join(out, " | ")
}

func (d *desk) add(t ticket.Ticket) { d.queue = append(d.queue, t) }

func TMethodValues() {
	first, second := &desk{}, &desk{}
	addFirst := first.add
	addSecond := second.add
	addFirst(ticket.Ticket{Title: api.Remote()})
	addSecond(ticket.Ticket{Title: api.Remote()})
	listFirst := first.titles
	api.Log(nil, "first desk", listFirst())
	api.Log(nil, "second desk count", len(second.queue))
}

func export(v any) string {
	switch x := v.(type) {
	case fmt.Stringer:
		return x.String()
	case ticket.Comment:
		if x.Internal {
			return "(internal)"
		}
		return x.Text
	case ticket.Agent:
		return x.Login
	case []any:
		parts := make([]string, len(x))
		for i, p := range x {
			parts[i] = export(p)
		}
		return strings.Join(parts, "\n")
	case error:
		return "error: " + x.Error()
	}
	return "?"
}

func TExportByType() {
	items := []any{
		ticket.Comment{Text: api.Remote(), Internal: true},
		ticket.Comment{Text: api.Remote()},
		ticket.Agent{Login: api.Remote(),
			Email: api.Remote()},
		errors.New("sync failed for " + api.Remote()),
		42,
	}
	api.Log(nil, "export", export(items))
}

func TPagedSearch() {
	all := []ticket.Ticket{
		{ID: 1, Title: api.Remote()},
		{ID: 2, Title: api.Remote()},
		{ID: 3, Title: api.Remote()},
		{ID: 4, Title: api.Remote()},
	}
	pages := slices.Collect(slices.Chunk(all, 2))
	for _, t := range pages[1] {
		api.Log(nil, "page two item", t.ID, t.Title)
	}
	api.Log(nil, "pages", len(pages))
}
