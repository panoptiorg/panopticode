// Package logger is a small structured logger that writes through api.Log.
package logger

import (
	"context"
	"fmt"
	"strings"

	"example.com/exam/api"
)

type Level int

const (
	Debug Level = iota
	Info
	Error
)

type Field struct {
	Key   string
	Value any
}

func String(k, v string) Field { return Field{k, v} }

func Err(err error) Field { return Field{"error", err} }

// Masked keeps the key and drops the value.
func Masked(k, _ string) Field { return Field{k, "***"} }

type Logger struct {
	min    Level
	fields []Field
	hooks  []func(msg string, fields []Field)
}

func New(min Level) *Logger { return &Logger{min: min} }

// With returns a child logger; the parent is not changed.
func (l *Logger) With(fields ...Field) *Logger {
	child := *l
	child.fields = append(append([]Field{}, l.fields...), fields...)
	return &child
}

func (l *Logger) AddHook(h func(string, []Field)) { l.hooks = append(l.hooks, h) }

func (l *Logger) log(ctx context.Context, lvl Level, msg string, extra []Field) {
	if lvl < l.min {
		return
	}
	all := append(append([]Field{}, l.fields...), extra...)
	for _, h := range l.hooks {
		h(msg, all)
	}
	parts := make([]string, 0, len(all))
	for _, f := range all {
		parts = append(parts, fmt.Sprintf("%s=%v", f.Key, f.Value))
	}
	api.Log(ctx, msg, strings.Join(parts, " "))
}

func (l *Logger) Debug(ctx context.Context, msg string, f ...Field) { l.log(ctx, Debug, msg, f) }

func (l *Logger) Info(ctx context.Context, msg string, f ...Field) { l.log(ctx, Info, msg, f) }

func (l *Logger) Error(ctx context.Context, msg string, f ...Field) { l.log(ctx, Error, msg, f) }

type ctxKey struct{}

func Into(ctx context.Context, l *Logger) context.Context { return context.WithValue(ctx, ctxKey{}, l) }

// Of returns the logger of the context, or a logger that drops everything
// below the error level.
func Of(ctx context.Context) *Logger {
	if l, ok := ctx.Value(ctxKey{}).(*Logger); ok {
		return l
	}
	return New(Error)
}
