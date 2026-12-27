package audit

import (
	"context"
	"strings"

	"example.com/exam/api"
)

func TDiffSkipsSameFields() {
	city := api.Remote()
	before := Profile{Email: api.Remote(), Phone: "100", City: city}
	after := Profile{Email: api.Remote(), Phone: "200", City: city}
	changes := Diff(before, after)
	api.Log(nil, "changes", changes)
}

func TRenderedLineAndFieldList() {
	before := Profile{Email: "a@corp", Phone: api.Remote()}
	after := Profile{Email: "a@corp", Phone: api.Remote()}
	e := Entry{Actor: "olga", Object: api.Remote(), Changes: Diff(before, after)}
	api.Log(nil, "line", render(e))
	api.Log(nil, "fields", fieldNames(e.Changes))
}

func TMaskedExportKeepsOriginal() {
	changes := []Change{
		{Field: "Passport", Old: api.Remote(),
			New: api.Remote()},
		{Field: "Title", Old: "junior", New: api.Remote()},
	}
	masked := mask(changes, "Passport")
	api.Log(nil, "export", asJSON(Entry{Actor: "hr", Changes: masked}))
	api.Log(nil, "stored old", changes[0].Old)
}

func TTrailFilteredByActor() {
	t := &Trail{}
	t.Record(Entry{Actor: "ivan", Object: api.Remote()})
	t.Record(Entry{Actor: "maria", Object: api.Remote()})
	t.Record(Entry{Actor: "ivan", Object: "contract-5"})
	api.Log(nil, "maria", t.ByActor("maria"))
	api.Log(nil, "last", t.Last())
	api.Log(nil, "nobody", t.ByActor("root"))
}

type changeRequest struct {
	Author   string
	Reviewer string
	Before   Profile
	After    Profile
	applied  bool
}

func (r *changeRequest) approve(by string, target *Profile) bool {
	if by == r.Author {
		return false
	}
	r.Reviewer = by
	*target = r.After
	r.applied = true
	return true
}

func TFourEyesChange() {
	live := Profile{Email: api.Remote(), City: "Perm"}
	req := &changeRequest{Author: "kim", Before: live, After: Profile{Email: api.Remote(),
		City: api.Remote()}}
	self := req.approve("kim", &live)
	api.Log(nil, "after self approval", self, live)
	if req.approve("lee", &live) {
		api.Log(nil, "live now", live.Email)
	}
	api.Log(nil, "was", req.Before.Email, req.Before.City)
}

type undoStack []func()

func (u *undoStack) set(dst *string, v string) {
	old := *dst
	*u = append(*u, func() { *dst = old })
	*dst = v
}

func (u *undoStack) rollback() {
	for i := len(*u) - 1; i >= 0; i-- {
		(*u)[i]()
	}
	*u = nil
}

func TRollbackRestoresOldValue() {
	p := Profile{Email: api.Remote(), Phone: "000"}
	var u undoStack
	u.set(&p.Email, api.Remote())
	u.set(&p.Phone, api.Remote())
	api.Log(nil, "edited email", p.Email)
	u.rollback()
	api.Log(nil, "restored email", p.Email)
	api.Log(nil, "restored phone", p.Phone)
}

type ctxKey int

const (
	actorKey ctxKey = iota
	reasonKey
)

func save(ctx context.Context, t *Trail, object string) {
	actor, _ := ctx.Value(actorKey).(string)
	t.Record(Entry{Actor: actor, Object: object})
	reason, ok := ctx.Value(reasonKey).(string)
	if ok {
		api.Log(ctx, "reason", reason)
	}
}

func TActorFromContext() {
	ctx := context.WithValue(context.Background(), actorKey, api.Remote())
	ctx = context.WithValue(ctx, reasonKey, api.Remote())
	t := &Trail{}
	save(ctx, t, "limits")
	e := t.Last()
	api.Log(ctx, "actor", e.Actor)
	api.Log(ctx, "object", e.Object)
}

type hook func(Entry)

type recorder struct {
	trail Trail
	hooks []hook
}

func (r *recorder) record(e Entry) {
	r.trail.Record(e)
	for _, h := range r.hooks {
		h(e)
	}
}

func TSubscribersSeeDifferentParts() {
	var actors, objects []string
	r := &recorder{}
	r.hooks = append(r.hooks, func(e Entry) { actors = append(actors, e.Actor) })
	r.hooks = append(r.hooks, func(e Entry) { objects = append(objects, strings.ToUpper(e.Object)) })
	r.record(Entry{Actor: api.Remote(), Object: "invoice"})
	r.record(Entry{Actor: "system", Object: api.Remote()})
	api.Log(nil, "actors", strings.Join(actors, ","))
	api.Log(nil, "objects", objects)
}

func TDeferredAuditOnFailure() {
	t := &Trail{}
	update := func(object, note string) (err error) {
		e := Entry{Actor: "svc", Object: object}
		defer func() {
			if p := recover(); p != nil {
				e.Changes = append(e.Changes, Change{Field: "panic", New: note})
			}
			t.Record(e)
		}()
		var m map[string]string
		m[object] = note
		return nil
	}
	_ = update(api.Remote(),
		api.Remote())
	last := t.Last()
	api.Log(nil, "object", last.Object)
	api.Log(nil, "note", last.Changes[0].New)
	api.Log(nil, "old value", last.Changes[0].Old, last.Actor)
}
