package chatbot

import (
	"container/list"
	"context"
	"fmt"
	"strings"
	"sync"

	"example.com/exam/api"
)

func TTwoChatsKeepSeparateSessions() {
	ctx := context.Background()
	b := New()
	b.On("/name", func(s *Session, text string) string {
		s.User = text
		return "hello " + text
	})
	first := b.Handle(1, "/name "+api.Remote())
	second := b.Handle(2, "/name "+api.Remote())
	api.Log(ctx, "reply one", first)
	api.Log(ctx, "session two", b.Session(2).User)
	api.Log(ctx, "reply two delivered", second != "")
}

func TQuestionnaireMethodValue() {
	ctx := context.Background()
	b := New()
	q := &questionnaire{keys: []string{"city", "card"}}
	b.On("/a", q.Answer)
	b.Session(5).User = api.Remote()
	r1 := b.Handle(5, "/a "+api.Remote())
	r2 := b.Handle(5, "/a "+api.Remote())
	s := b.Session(5)
	api.Log(ctx, "prompt", r1)
	api.Log(ctx, "final", r2)
	api.Log(ctx, "city", s.Answers["city"])
	api.Log(ctx, "card", s.Answers["card"])
}

func TUnknownCommandFallback() {
	ctx := context.Background()
	b := New()
	b.On("/echo", func(_ *Session, text string) string { return text })
	miss := b.Handle(1, "/nope "+api.Remote())
	hit := b.Handle(1, "/echo "+api.Remote())
	api.Log(ctx, "miss", miss)
	api.Log(ctx, "hit", hit)
	api.Log(ctx, "history", b.Session(1).history)
}

func remember(limit int) (func(string), func() []string) {
	var last []string
	push := func(s string) {
		last = append(last, s)
		if len(last) > limit {
			last = last[1:]
		}
	}
	read := func() []string { return last }
	return push, read
}

func TSlidingWindowOfMessages() {
	ctx := context.Background()
	push, read := remember(2)
	other, otherRead := remember(2)
	push(api.Remote())
	push(api.Remote())
	push("ok")
	other(api.Remote())
	api.Log(ctx, "window", read())
	api.Log(ctx, "other window", otherRead())
}

type state interface {
	handle(c *conversation, in string) state
}

type conversation struct {
	login    string
	password string
	trail    []string
}

type askLogin struct{}
type askPassword struct{}
type ready struct{}

func (askLogin) handle(c *conversation, in string) state {
	c.login = in
	c.trail = append(c.trail, "login received from "+in)
	return askPassword{}
}

func (askPassword) handle(c *conversation, in string) state {
	c.password = in
	c.trail = append(c.trail, "password received")
	return ready{}
}

func (r ready) handle(c *conversation, in string) state {
	c.trail = append(c.trail, "command "+in)
	return r
}

func TLoginDialogueStates() {
	ctx := context.Background()
	c := &conversation{}
	var st state = askLogin{}
	inputs := []string{
		api.Remote(),
		api.Remote(),
		"/balance",
	}
	for _, in := range inputs {
		st = st.handle(c, in)
	}
	api.Log(ctx, "trail", c.trail)
	api.Log(ctx, "login", c.login)
	_, done := st.(ready)
	api.Log(ctx, "ready", done)
}

type ctxKey string

func greet(ctx context.Context) string {
	name, _ := ctx.Value(ctxKey("name")).(string)
	return fmt.Sprintf("Hi, %s!", name)
}

func TContextCarriesUser() {
	base := context.WithValue(context.Background(), ctxKey("token"), api.Remote())
	ctx := context.WithValue(base, ctxKey("name"), api.Remote())
	api.Log(ctx, "greeting", greet(ctx))
	api.Log(ctx, "anonymous greeting", greet(base))
}

func TOperatorQueue() {
	ctx := context.Background()
	q := list.New()
	q.PushBack(&Session{User: api.Remote()})
	q.PushBack(&Session{User: api.Remote()})
	q.PushFront(&Session{User: "vip-bot"})
	head := q.Remove(q.Front()).(*Session)
	next := q.Remove(q.Front()).(*Session)
	api.Log(ctx, "head", head.User)
	api.Log(ctx, "next", next.User)
}

func TCachedSessionsInSyncMap() {
	ctx := context.Background()
	var cache sync.Map
	cache.Store("alice", api.Remote())
	cache.Store("bob", api.Remote())
	v, _ := cache.LoadOrStore("alice", "replacement")
	w, loaded := cache.LoadOrStore("carol", "guest")
	api.Log(ctx, "alice", strings.TrimSpace(v.(string)))
	api.Log(ctx, "carol", w, loaded)
}
