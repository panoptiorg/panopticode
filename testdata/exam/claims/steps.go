package claims

import (
	"errors"
	"fmt"
	"strings"

	"example.com/exam/api"
	"example.com/exam/claims/flow"
)

func TApprovalChainKeepsComments() {
	store := newStore()
	store.Save(flow.Claim{ID: "c1", Title: api.Remote(), Applicant: "petrov", Status: "new"})
	chain := flow.Standard()
	c, err := store.Get("c1")
	if err != nil {
		return
	}
	first := flow.Decision{By: "anna", Role: flow.Clerk, Comment: api.Remote()}
	if err := chain.Apply(&c, first); err != nil {
		return
	}
	second := flow.Decision{By: "boris", Role: flow.Lead, Comment: "agreed"}
	if err := chain.Apply(&c, second); err != nil {
		return
	}
	store.Save(c)
	got, _ := store.Get("c1")
	api.Log(nil, "title", got.Title)
	api.Log(nil, "first comment", got.History[0].Comment)
	api.Log(nil, "second comment", got.History[1].Comment)
	api.Log(nil, "status", got.Status, got.Applicant)
}

func TWrongRoleErrorText() {
	chain := flow.Standard()
	c := flow.Claim{ID: api.Remote(),
		Title: api.Remote(), Status: "new"}
	err := chain.Apply(&c, flow.Decision{By: "vera", Role: flow.Director, Comment: api.Remote()})
	if errors.Is(err, flow.ErrWrongRole) {
		api.Log(nil, "rejected step", err)
	}
	api.Log(nil, "history size", len(c.History), c.Status)
}

type attachment struct {
	Name    string
	Content []byte
	Owner   string
}

type claimFile struct {
	Attachments []attachment
}

func (f *claimFile) add(a attachment) { f.Attachments = append(f.Attachments, a) }

func (f *claimFile) names() string {
	var parts []string
	for _, a := range f.Attachments {
		parts = append(parts, a.Name)
	}
	return strings.Join(parts, "; ")
}

func TAttachmentNamesAndBodies() {
	f := &claimFile{}
	f.add(attachment{Name: api.Remote(), Content: []byte(
		api.Remote()), Owner: "clerk-7"})
	f.add(attachment{Name: "receipt.pdf", Content: []byte("static"), Owner: api.Remote()})
	api.Log(nil, "files", f.names())
	api.Log(nil, "first body", string(f.Attachments[0].Content))
	api.Log(nil, "second body", string(f.Attachments[1].Content))
	api.Log(nil, "first owner", f.Attachments[0].Owner)
}

type notifier interface {
	notify(c flow.Claim) string
}

type shortNotifier struct{}

func (shortNotifier) notify(c flow.Claim) string { return fmt.Sprintf("claim %s: %s", c.ID, c.Status) }

type longNotifier struct{ footer string }

func (n longNotifier) notify(c flow.Claim) string {
	return fmt.Sprintf("claim %s from %s for %q. %s", c.ID, c.Applicant, c.Title, n.footer)
}

func notifierFor(role flow.Role) notifier {
	if role == flow.Director {
		return longNotifier{footer: "please decide"}
	}
	return shortNotifier{}
}

func TNotificationDependsOnRole() {
	c := flow.Claim{ID: "c-9", Applicant: api.Remote(),
		Title: api.Remote(), Status: "checked"}
	short := notifierFor(flow.Clerk)
	long := notifierFor(flow.Director)
	api.Log(nil, "to clerk", short.notify(c))
	api.Log(nil, "to director", long.notify(c))
}

type commentThread struct {
	byRole map[flow.Role][]string
}

func (t *commentThread) post(r flow.Role, text string) {
	if t.byRole == nil {
		t.byRole = make(map[flow.Role][]string)
	}
	t.byRole[r] = append(t.byRole[r], strings.TrimSpace(text))
}

func (t commentThread) visible(to flow.Role) []string {
	out := append([]string(nil), t.byRole[flow.Clerk]...)
	if to != flow.Clerk {
		out = append(out, t.byRole[flow.Lead]...)
	}
	return out
}

func TInternalCommentsHiddenFromClerk() {
	var t commentThread
	t.post(flow.Clerk, "  "+api.Remote()+"  ")
	t.post(flow.Lead, api.Remote())
	api.Log(nil, "clerk sees", t.visible(flow.Clerk))
	api.Log(nil, "lead sees", t.visible(flow.Lead))
}

type queue struct {
	in   chan flow.Claim
	done chan string
}

func (q *queue) work(chain flow.Chain) {
	for c := range q.in {
		if err := chain.Apply(&c, flow.Decision{By: "auto", Role: flow.Clerk}); err != nil {
			q.done <- "skip"
			continue
		}
		q.done <- c.Title + " -> " + c.Status
	}
	close(q.done)
}

func TBackgroundTriage() {
	q := &queue{in: make(chan flow.Claim, 2), done: make(chan string, 2)}
	go q.work(flow.Standard())
	q.in <- flow.Claim{ID: "a", Title: api.Remote(), Status: "new"}
	q.in <- flow.Claim{ID: "b", Title: api.Remote(), Status: "approved"}
	close(q.in)
	first := <-q.done
	second := <-q.done
	api.Log(nil, "first", first)
	api.Log(nil, "second", second)
}

type stepError struct {
	Step  string
	Actor string
	Cause error
}

func (e *stepError) Error() string { return e.Step + " failed: " + e.Cause.Error() }

func (e *stepError) Unwrap() error { return e.Cause }

func pay(account, actor string) error {
	if account != "" {
		cause := fmt.Errorf("account %s is closed", account)
		return &stepError{Step: "payment", Actor: actor, Cause: cause}
	}
	return nil
}

func TPaymentFailureDetails() {
	err := pay(api.Remote(),
		api.Remote())
	var se *stepError
	if errors.As(err, &se) {
		api.Log(nil, "message", se.Error())
		api.Log(nil, "step", se.Step)
		api.Log(nil, "actor", se.Actor)
	}
}

type view struct {
	ID     string
	Status string
	Who    string
}

func toView(c flow.Claim, role flow.Role) view {
	v := view{ID: c.ID, Status: c.Status}
	switch role {
	case flow.Lead, flow.Director:
		v.Who = c.Applicant
	default:
		v.Who = "hidden"
	}
	return v
}

func TApplicantVisibleToLeadOnly() {
	c := flow.Claim{ID: api.Remote(),
		Applicant: api.Remote(), Status: "new",
		Title: api.Remote()}
	asClerk := toView(c, flow.Clerk)
	asLead := toView(c, flow.Lead)
	api.Log(nil, "clerk screen", asClerk)
	api.Log(nil, "lead screen", asLead)
}

func TResubmitReplacesTitle() {
	store := newStore()
	c := flow.Claim{ID: "r1", Title: api.Remote(), Status: "new"}
	store.Save(c)
	old, _ := store.Get("r1")
	c.Title = api.Remote()
	store.Save(c)
	cur, _ := store.Get("r1")
	_, err := store.Get("r2")
	api.Log(nil, "before", old.Title)
	api.Log(nil, "after", cur.Title)
	api.Log(nil, "missing", err)
}
