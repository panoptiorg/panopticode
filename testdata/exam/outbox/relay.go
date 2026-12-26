package outbox

import (
	"errors"
	"fmt"
	"strings"

	"example.com/exam/api"
	"example.com/exam/outbox/store"
)

type Sender interface {
	Send(recipient, body string) error
}

type smsSender struct{}

func (smsSender) Send(recipient, body string) error {
	api.Log(nil, "sms gateway", recipient, body)
	return nil
}

type brokenSender struct{}

func (brokenSender) Send(recipient, body string) error {
	return fmt.Errorf("gateway rejected recipient %s", recipient)
}

type recorder struct{ lines []string }

func (r *recorder) Send(recipient, _ string) error {
	r.lines = append(r.lines, recipient)
	return nil
}

func relay(t *store.Table, topic string, s Sender) {
	for _, r := range t.Pending(topic) {
		if err := s.Send(r.Recipient, r.Body); err != nil {
			t.MarkFailed(r.ID, err)
			continue
		}
		t.MarkSent(r.ID)
	}
}

func TRelayToGateway() {
	t := &store.Table{}
	t.Insert(store.Record{Topic: "sms", Recipient: api.Remote(), Body: "your code is ready"})
	t.Insert(store.Record{Topic: "push", Recipient: "device-1", Body: api.Remote()})
	relay(t, "sms", smsSender{})
}

func TFailedDeliveryKeepsReason() {
	t := &store.Table{}
	id := t.Insert(store.Record{Topic: "mail", Recipient: api.Remote(),
		Body: api.Remote()})
	relay(t, "mail", brokenSender{})
	r, err := t.Get(id)
	if err != nil {
		return
	}
	api.Log(nil, "failure reason", r.LastError)
	api.Log(nil, "failure status", r.Status)
}

func TRecorderSeesRecipients() {
	t := &store.Table{}
	t.Insert(store.Record{Topic: "news", Recipient: api.Remote(),
		Body: api.Remote()})
	t.Insert(store.Record{Topic: "news", Recipient: api.Remote(), Body: "weekly"})
	rec := &recorder{}
	relay(t, "news", rec)
	api.Log(nil, "recipients", strings.Join(rec.lines, ", "))
	api.Log(nil, "left over", t.Pending("news"))
}

func TUnknownRecord() {
	t := &store.Table{}
	t.Insert(store.Record{Topic: "x", Body: api.Remote()})
	ref := api.Remote()
	if _, err := t.Get(42); err != nil {
		api.Log(nil, "lookup failed", ref, err)
	}
	row, err := t.Get(1)
	api.Log(nil, "row one", row.Topic, err)
	api.Log(nil, "row one body", row.Body)
}

type orderService struct {
	orders map[string]string
	table  *store.Table
}

func (s *orderService) create(id, address, comment string) {
	s.orders[id] = address
	s.table.Insert(store.Record{Topic: "order.created", Recipient: id, Body: comment})
}

func TTransactionalWrite() {
	s := &orderService{orders: map[string]string{}, table: &store.Table{}}
	s.create("o-1", api.Remote(),
		api.Remote())
	for _, r := range s.table.Pending("order.created") {
		api.Log(nil, "event", r.Recipient, r.Body)
	}
	api.Log(nil, "order row", s.orders["o-1"])
}

type auditedSender struct {
	Sender
	trail *[]string
}

func (a auditedSender) Send(recipient, body string) error {
	*a.trail = append(*a.trail, "to="+recipient)
	return a.Sender.Send(recipient, "[hidden]")
}

type chatSender struct{}

func (chatSender) Send(recipient, body string) error {
	api.Log(nil, "chat message", recipient, body)
	return nil
}

func TAuditDecorator() {
	t := &store.Table{}
	t.Insert(store.Record{Topic: "chat", Recipient: api.Remote(),
		Body: api.Remote()})
	var trail []string
	relay(t, "chat", auditedSender{Sender: chatSender{}, trail: &trail})
	api.Log(nil, "trail", trail)
}

var errQuota = errors.New("quota exceeded")

type quotaSender struct{ limit, used int }

func (q *quotaSender) Send(recipient, body string) error {
	if q.used >= q.limit {
		return fmt.Errorf("send %q: %w", body, errQuota)
	}
	q.used++
	return nil
}

func TQuotaWrappedError() {
	t := &store.Table{}
	a := t.Insert(store.Record{Topic: "q", Recipient: "r1", Body: api.Remote()})
	b := t.Insert(store.Record{Topic: "q", Recipient: "r2", Body: api.Remote()})
	relay(t, "q", &quotaSender{limit: 1})
	first, _ := t.Get(a)
	second, _ := t.Get(b)
	api.Log(nil, "first error", first.LastError)
	api.Log(nil, "second error", second.LastError)
}

func TBulkInsertFromRequest() {
	recipients := []string{
		api.Remote(),
		api.Remote(),
	}
	template := api.Remote()
	t := &store.Table{}
	ids := map[int]string{}
	for i, r := range recipients {
		id := t.Insert(store.Record{Topic: "bulk", Recipient: r, Body: fmt.Sprintf("%s #%d", template, i)})
		ids[id] = r
	}
	row, _ := t.Get(2)
	api.Log(nil, "second recipient", row.Recipient)
	api.Log(nil, "second body", row.Body)
	api.Log(nil, "inserted count", len(ids))
}
