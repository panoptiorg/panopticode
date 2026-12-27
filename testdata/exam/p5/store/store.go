package store

import "strings"

type Record struct {
	Public string
	secret string
}

func New(pub, sec string) *Record { return &Record{Public: pub, secret: sec} }
func (r *Record) Secret() string  { return r.secret }

func (r *Record) Masked() *Record { return &Record{Public: r.Public, secret: "***"} }

type Store interface {
	Save(k string, r *Record)
	Load(k string) *Record
}

type Mem struct{ data map[string]*Record }

func NewMem() *Mem                      { return &Mem{data: map[string]*Record{}} }
func (m *Mem) Save(k string, r *Record) { m.data[strings.ToLower(k)] = r }
func (m *Mem) Load(k string) *Record    { return m.data[strings.ToLower(k)] }

var Default = "none"
var Last string
