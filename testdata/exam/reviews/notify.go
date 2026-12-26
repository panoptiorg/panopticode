package reviews

import (
	"context"
	"strings"
	"text/template"

	"example.com/exam/api"
)

// TReplyTemplate renders a reply to the buyer.
func TReplyTemplate() {
	tpl := template.Must(template.New("reply").Parse("Dear {{.Author}}, thanks for {{.Stars}} stars"))
	r := Review{
		Author: api.Remote(),
		Text:   api.Remote(), Stars: 4,
	}
	var sb strings.Builder
	if err := tpl.Execute(&sb, r); err != nil {
		return
	}
	api.Log(context.Background(), "reply", sb.String())
	api.Log(context.Background(), "template", tpl.Name())
}

type notifier interface {
	notify(r Review) string
}

type mail struct{ from string }

func (m mail) notify(r Review) string { return m.from + ": " + r.Text }

type sms struct{ sign string }

func (s sms) notify(r Review) string { return s.sign + " call " + r.Phone }

type multi []notifier

func (m multi) notify(r Review) string {
	parts := make([]string, 0, len(m))
	for _, n := range m {
		parts = append(parts, n.notify(r))
	}
	return strings.Join(parts, " | ")
}

// TNotifiers sends the same review by different channels.
func TNotifiers() {
	r := Review{
		Text:  api.Remote(),
		Phone: api.Remote(),
	}
	m := mail{from: api.Remote()}
	s := sms{sign: "shop"}
	api.Log(context.Background(), "mail", m.notify(r))
	api.Log(context.Background(), "sms", s.notify(r))
	api.Log(context.Background(), "both", multi{m, s}.notify(r))
}

type draftStore struct {
	drafts []Review
}

func (d *draftStore) last() *Review { return &d.drafts[len(d.drafts)-1] }

// TDraftEdits edits the latest draft only.
func TDraftEdits() {
	d := &draftStore{}
	d.drafts = append(d.drafts, Review{ID: "1", Text: api.Remote()})
	d.drafts = append(d.drafts, Review{ID: "2", Text: api.Remote()})
	d.last().Text = "removed by moderator"
	d.last().Author = api.Remote()
	api.Log(context.Background(), "older", d.drafts[0])
	api.Log(context.Background(), "latest", *d.last())
}

// TAverageLine counts stars and names no author.
func TAverageLine() {
	list := []Review{
		{Author: api.Remote(), Stars: 4},
		{Author: api.Remote(), Stars: 2},
	}
	total := 0
	names := []string{}
	for i := range list {
		total += list[i].Stars
		if list[i].Stars < 3 {
			names = append(names, list[i].Author)
		}
	}
	api.Log(context.Background(), "average", total/len(list))
	api.Log(context.Background(), "unhappy", strings.Join(names, ","))
}
