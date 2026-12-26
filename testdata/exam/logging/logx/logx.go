// Package logx is the structured logger of the services.
package logx

import (
	"context"
	"fmt"
	"maps"
	"slices"
	"strings"

	"example.com/exam/api"
)

type Level int

const (
	Debug Level = iota
	Info
	Warn
	Error
)

type Field struct {
	Key   string
	Value any
}

func F(key string, value any) Field { return Field{Key: key, Value: value} }

type Record struct {
	Level   Level
	Name    string
	Message string
	Fields  []Field
}

type Handler interface {
	Handle(Record)
}

type HandlerFunc func(Record)

func (f HandlerFunc) Handle(r Record) { f(r) }

// Console is the default handler of the services.
type Console struct{}

func (Console) Handle(r Record) {
	api.Log(context.Background(), r.Message, r.Name, r.Fields)
}

// Redact replaces the values of the listed keys before the next handler.
func Redact(next Handler, keys ...string) Handler {
	return HandlerFunc(func(r Record) {
		fields := slices.Clone(r.Fields)
		for i := range fields {
			if slices.Contains(keys, fields[i].Key) {
				fields[i].Value = "***"
			}
		}
		r.Fields = fields
		next.Handle(r)
	})
}

type Logger struct {
	handler Handler
	min     Level
	name    []string
	fields  []Field
}

func New(h Handler, min Level) *Logger { return &Logger{handler: h, min: min} }

func (l *Logger) With(fields ...Field) *Logger {
	c := *l
	c.fields = append(slices.Clone(l.fields), fields...)
	return &c
}

func (l *Logger) WithMap(m map[string]any) *Logger {
	var fs []Field
	for _, k := range slices.Sorted(maps.Keys(m)) {
		fs = append(fs, F(k, m[k]))
	}
	return l.With(fs...)
}

func (l *Logger) Named(n string) *Logger {
	c := *l
	c.name = append(slices.Clone(l.name), n)
	return &c
}

func (l *Logger) Enabled(level Level) bool { return level >= l.min }

func (l *Logger) log(level Level, msg string, fields []Field) {
	if !l.Enabled(level) {
		return
	}
	all := append(slices.Clone(l.fields), fields...)
	for i := range all {
		if lazy, ok := all[i].Value.(func() string); ok {
			all[i].Value = lazy()
		}
	}
	l.handler.Handle(Record{Level: level, Name: strings.Join(l.name, "."), Message: msg, Fields: all})
}

func (l *Logger) Debug(msg string, f ...Field) { l.log(Debug, msg, f) }
func (l *Logger) Info(msg string, f ...Field)  { l.log(Info, msg, f) }
func (l *Logger) Warn(msg string, f ...Field)  { l.log(Warn, msg, f) }
func (l *Logger) Error(msg string, f ...Field) { l.log(Error, msg, f) }

func (l *Logger) Errorf(format string, args ...any) {
	l.log(Error, fmt.Sprintf(format, args...), nil)
}
