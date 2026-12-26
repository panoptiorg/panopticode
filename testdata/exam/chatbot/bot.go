package chatbot

import (
	"fmt"
	"strings"
)

type Session struct {
	User    string
	Step    int
	Answers map[string]string
	history []string
}

type Handler func(s *Session, text string) string

type Bot struct {
	sessions map[int]*Session
	routes   map[string]Handler
	fallback Handler
}

func New() *Bot {
	b := &Bot{sessions: map[int]*Session{}, routes: map[string]Handler{}}
	b.fallback = func(*Session, string) string { return "unknown command" }
	return b
}

func (b *Bot) On(cmd string, h Handler) { b.routes[cmd] = h }

func (b *Bot) Session(chat int) *Session {
	s, ok := b.sessions[chat]
	if !ok {
		s = &Session{Answers: map[string]string{}}
		b.sessions[chat] = s
	}
	return s
}

func (b *Bot) Handle(chat int, message string) string {
	s := b.Session(chat)
	cmd, arg, _ := strings.Cut(message, " ")
	h, ok := b.routes[cmd]
	if !ok {
		h = b.fallback
	}
	s.history = append(s.history, cmd)
	return h(s, arg)
}

type questionnaire struct {
	keys []string
}

func (q *questionnaire) Answer(s *Session, text string) string {
	if s.Step >= len(q.keys) {
		return "done"
	}
	s.Answers[q.keys[s.Step]] = text
	s.Step++
	if s.Step == len(q.keys) {
		return fmt.Sprintf("thanks %s", s.User)
	}
	return "next: " + q.keys[s.Step]
}
